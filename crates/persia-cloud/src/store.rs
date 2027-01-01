//! [`CloudStorage`]: the `Storage` of SPEC §10.1 over `object_store`, on the store's own I/O thread (SPEC §10.1.2).

use std::borrow::Cow;
use std::fmt;
use std::future::Future;
use std::io;
use std::ops::Range;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime};

use bytes::Bytes;
use object_store::aws::AmazonS3Builder;
use object_store::azure::MicrosoftAzureBuilder;
use object_store::gcp::{GcpCredential, GoogleCloudStorageBuilder};
use object_store::memory::InMemory;
use object_store::path::Path;
use object_store::{
    ClientOptions, ObjectStore, ObjectStoreExt, PutMode, PutOptions, PutPayload, RetryConfig,
    StaticCredentialProvider, UpdateVersion,
};

use persia_storage::retry::{Clock, Jitter, RetryPolicy};
use persia_storage::{
    ByteSource, Capabilities, CloudProvider, CloudUrl, Error, ErrorKind, InvalidKey, Key,
    KeyDefect, KeyPrefix, ObjectMeta, ObjectVersion, Op, PutOutcome, Result, Storage, check_range,
    range_source,
};

use crate::chain::{AzurePlan, GCS_BASE_URL, GcsPlan, METADATA_HOSTS, Refusal, S3Plan};
use crate::driver::Driver;
use crate::endpoint::{ENDPOINT_RULE, Endpoint, redact};
use crate::environment::Environment;
use crate::errors::{self, Bucket};
use crate::http::Connector;
use crate::options::CloudOptions;
use crate::proxy;

/// The longest object name S3 and GCS accept, in bytes (Azure's limit, 1024 characters, is no shorter).
const MAX_NAME_LEN: usize = 1024;

/// The most one request of a compare-and-swap takes, its whole answer included: the object is a lease of 52 bytes.
const SWAP_REQUEST: Duration = Duration::from_secs(5);

/// How long a compare-and-swap, or the read before it, is retried.
const SWAP_CALL: Duration = Duration::from_secs(10);

/// A key the library refuses as an object name, in Persia's words (its own error is not shown: SPEC §10.1.2, Errors).
const NOT_A_NAME: &str = "not an object name the provider's library accepts";

/// A store could not be opened.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum OpenError {
    /// The store's environment, a credentials file or the provider's library refused the configuration (SPEC §10.3):
    /// a variable set without the one it needs, a credentials file of a type the library cannot use, an endpoint of
    /// the environment with user information. The reason is Persia's: it names a variable, an option or where a file
    /// came from, never a value or a library's text (SPEC §10.1.2, Errors).
    #[error("cannot open {url}: {reason}")]
    Config {
        /// The URL, in its canonical text.
        url: String,
        /// Why, in Persia's words.
        reason: String,
    },
    /// [`CloudOptions::credentials`] are for another provider than the URL's (SPEC §10.3).
    #[error("cannot open {url}: the credentials are for {provider}")]
    Credentials {
        /// The URL, in its canonical text.
        url: String,
        /// The provider the credentials are for.
        provider: CloudProvider,
    },
    /// The provider of the URL has no backend in this build.
    #[error("{url}: no backend of this build opens {provider} URLs")]
    Provider {
        /// The URL, in its canonical text.
        url: String,
        /// Its provider.
        provider: CloudProvider,
    },
    /// An option breaks its rule: a timeout below 1 ms or above 1 h (SPEC §10.1.2), an endpoint or a proxy that is
    /// not of the form SPEC §10.3 gives, a session token on credentials other than AWS keys.
    #[error("CloudOptions::{option}: {reason}")]
    InvalidOption {
        /// The option.
        option: &'static str,
        /// Its rule.
        reason: &'static str,
    },
    /// The store's I/O thread or its runtime could not be started.
    #[error("cannot start the cloud I/O thread")]
    Thread(#[source] io::Error),
}

/// S3, GCS or Azure Blob Storage as a [`Storage`] (SPEC §10.1.2): every key is an object under the URL's prefix, every
/// call runs on the store's own I/O thread and is retried by its [`RetryPolicy`] alone.
///
/// Dropping the store stops its thread and waits for it up to 5 s (ADR-0078 decision 4).
pub struct CloudStorage {
    driver: Driver,
    store: Arc<dyn ObjectStore>,
    root: Option<Key>,
    bucket: Bucket,
    /// The `conditional_put` capability: what the options claim, until the endpoint answers a conditional create
    /// with a 501 (SPEC §10.1.2, Capabilities).
    conditional_put: AtomicBool,
    /// The `compare_and_swap` capability: what the options claim, until a 501 to a conditional update.
    compare_and_swap: AtomicBool,
    /// Why the options claim no conditional create, for the warning; `None` when they claim it, so a capability
    /// found withdrawn was withdrawn by a 501 (one flag, so no thread can see a reason that disagrees with it).
    unclaimed: Option<&'static str>,
    /// The same for a compare-and-swap.
    unclaimed_swap: Option<&'static str>,
    /// Whether a conditional update names a generation (GCS) and not an `ETag` (S3, Azure, and the in-memory stand-in
    /// for any provider).
    generations: bool,
    /// Whether the refusal's warning was given: once per store, not once per call.
    warned: AtomicBool,
    /// The same for a compare-and-swap.
    warned_swap: AtomicBool,
    retry: RetryPolicy,
    budget: Option<Duration>,
    clock: Arc<dyn Clock>,
    jitter: Arc<Jitter>,
    /// What `Debug` shows of the configuration: never a secret (SPEC §10.1.2, Secrets).
    shown: Shown,
}

/// The configuration of a store as its `Debug` shows it.
#[derive(Debug, Default)]
struct Shown {
    /// The credential step, in words (`instance metadata (IMDSv2)`, `AZURE_STORAGE_KEY`, ...).
    credentials: String,
    /// The endpoint without user information, query or fragment.
    endpoint: Option<String>,
    proxy: proxy::Plan,
}

impl CloudStorage {
    /// Opens the store `url` names with `options`. No request is made: the first call makes one, and fetches the
    /// credentials then. What the store reads from its machine is SPEC §10.3's: the options' [`Environment`], or a
    /// snapshot of the process environment taken now, decides the credential step and the proxy, and a GCS
    /// credentials file is read now, so one of a type the library cannot use fails the open.
    ///
    /// Its HTTP client installs rustls's ring crypto provider as the process default when none is installed: a later
    /// `install_default` elsewhere in the process then returns an error, and a provider the process installed first is
    /// the one the store's TLS uses (SPEC §10.1.2).
    ///
    /// # Errors
    /// [`OpenError`]: an option breaks its rule, the credentials are another provider's, the environment or a
    /// credentials file refuses the configuration (each named, never quoted), or the I/O thread could not start.
    pub fn open(url: &CloudUrl, options: CloudOptions) -> Result<Self, OpenError> {
        check(&options)?;
        let config = |refusal: Refusal| OpenError::Config {
            url: url.to_string(),
            reason: refusal.into_reason(),
        };
        if let Some(credentials) = &options.credentials
            && credentials.provider() != url.provider()
        {
            return Err(OpenError::Credentials {
                url: url.to_string(),
                provider: credentials.provider(),
            });
        }
        let environment = options
            .environment
            .clone()
            .unwrap_or_else(Environment::from_process);
        let plan = Plan::resolve(url, &options, &environment)?;
        let mut proxy =
            proxy::Plan::resolve(options.proxy.as_ref(), &environment).map_err(config)?;
        // The default instance metadata hosts and the credential endpoints the store's environment names (container,
        // identity, an instance metadata override) never go through a proxy; STS and the OAuth authorities do, and so
        // does a GCE metadata host the library takes from the process until ROADMAP 12.1.22 (SPEC §10.3).
        proxy.exclude(METADATA_HOSTS.iter().map(|host| (*host).to_owned()));
        proxy.exclude(plan.hosts());
        let shown = Shown {
            credentials: plan.describe(),
            endpoint: shown_endpoint(&options),
            proxy: proxy.clone(),
        };
        let store = build(url, &options, &plan, Connector::new(&options, proxy))?;
        let mut store = Self::with_store(url, options, store, shown)?;
        store.generations = url.provider() == CloudProvider::Gcs;
        Ok(store)
    }

    /// The same store over an in-memory stand-in for the provider: every path of this crate but the HTTP requests
    /// (the I/O thread, the key layout, the retries and the error mapping), for tests. Nothing is kept after the drop,
    /// and nothing is read from the environment: credentials and proxies are not used.
    ///
    /// # Errors
    /// [`OpenError::InvalidOption`]: an option breaks its rule; [`OpenError::Thread`]: the I/O thread could not start.
    pub fn in_memory(url: &CloudUrl, options: CloudOptions) -> Result<Self, OpenError> {
        check(&options)?;
        let shown = Shown {
            credentials: "none (in memory)".to_owned(),
            endpoint: shown_endpoint(&options),
            proxy: proxy::Plan::default(),
        };
        Self::with_store(url, options, Arc::new(InMemory::new()), shown)
    }

    fn with_store(
        url: &CloudUrl,
        options: CloudOptions,
        store: Arc<dyn ObjectStore>,
        shown: Shown,
    ) -> Result<Self, OpenError> {
        Ok(Self {
            driver: Driver::start().map_err(OpenError::Thread)?,
            store,
            root: url.prefix().cloned(),
            bucket: Bucket {
                provider: url.provider(),
                name: match url.account() {
                    Some(account) => format!("{account}/{}", url.bucket()),
                    None => url.bucket().to_owned(),
                },
            },
            conditional_put: AtomicBool::new(options.claims_conditional_put()),
            compare_and_swap: AtomicBool::new(options.claims_compare_and_swap()),
            unclaimed: if options.claims_conditional_put() {
                None
            } else if options.conditional_put == Some(false) {
                Some("conditional_put(false) turned it off")
            } else {
                Some(
                    "an overridden endpoint claims no atomic conditional create unless conditional_put(true) says so",
                )
            },
            unclaimed_swap: if options.claims_compare_and_swap() {
                None
            } else if options.compare_and_swap == Some(false) {
                Some("compare_and_swap(false) turned it off")
            } else {
                Some(
                    "an overridden endpoint claims no atomic conditional update unless compare_and_swap(true) says so",
                )
            },
            generations: false,
            warned: AtomicBool::new(false),
            warned_swap: AtomicBool::new(false),
            retry: options.retry,
            budget: options.request_budget,
            clock: options.clock,
            jitter: options.jitter,
            shown,
        })
    }

    /// The object name of `key`: `<prefix>/<key>`, or `key` at the bucket's root (SPEC §10.1.2).
    fn name(&self, key: &str) -> String {
        match &self.root {
            Some(root) => format!("{root}/{key}"),
            None => key.to_owned(),
        }
    }

    fn path(&self, key: &Key, op: Op) -> Result<Path> {
        let name = self.name(key.as_str());
        if name.len() > MAX_NAME_LEN {
            // Refused before any request: the provider would answer 400 (S3's `KeyTooLong`), an `Io` error.
            return Err(Error::InvalidKey(InvalidKey {
                key: key.as_str().to_owned(),
                defect: KeyDefect::ObjectNameTooLong {
                    len: name.len(),
                    max: MAX_NAME_LEN,
                },
            }));
        }
        // A `Key` has no character object_store's paths refuse (control characters, `.` and `..` segments, empty
        // segments), so this does not fail; should it, the key is not one this store can name.
        Path::parse(name).map_err(|_| Error::Io {
            op,
            target: key.as_str().to_owned(),
            source: io::Error::new(io::ErrorKind::InvalidInput, NOT_A_NAME),
        })
    }

    /// One attempt of `future` on the I/O thread, its error mapped.
    fn once<T, F>(&self, op: Op, target: &str, key: Option<&Key>, future: F) -> Result<T>
    where
        T: Send + 'static,
        F: Future<Output = object_store::Result<T>> + Send + 'static,
    {
        match self.driver.run(future) {
            Ok(Ok(value)) => Ok(value),
            Ok(Err(err)) => Err(errors::map(err, op, target, key, &self.bucket)),
            Err(stopped) => Err(errors::stopped(op, target, stopped)),
        }
    }

    /// The request budget's deadline for a call starting now (SPEC §10.1); `None` when unlimited.
    fn deadline(&self) -> Option<Duration> {
        persia_storage::retry::deadline(&*self.clock, self.budget)
    }

    /// The same for a compare-and-swap and the read before it: at most [`SWAP_CALL`], whatever the budget. Who holds
    /// a lease must hear that the store does not answer while there is time to ask again (SPEC §10.1.2).
    fn swap_deadline(&self) -> Option<Duration> {
        let budget = self
            .budget
            .map_or(SWAP_CALL, |budget| budget.min(SWAP_CALL));
        persia_storage::retry::deadline(&*self.clock, Some(budget))
    }

    /// One request of a compare-and-swap, given up on after [`SWAP_REQUEST`] as a whole.
    fn exchange<T, F>(&self, op: Op, key: &Key, future: F) -> Result<object_store::Result<T>>
    where
        T: Send + 'static,
        F: Future<Output = object_store::Result<T>> + Send + 'static,
    {
        let answer = self
            .driver
            .run(async move { tokio::time::timeout(SWAP_REQUEST, future).await })
            .map_err(|stopped| errors::stopped(op, key.as_str(), stopped))?;
        answer.map_err(|_elapsed| {
            errors::transient(
                op,
                key.as_str(),
                io::Error::new(io::ErrorKind::TimedOut, "no whole answer in time"),
            )
        })
    }

    /// `make()`'s future, retried by the store's policy within `deadline` (SPEC §10.1).
    fn call<T, F, M>(
        &self,
        deadline: Option<Duration>,
        op: Op,
        target: &str,
        key: Option<&Key>,
        make: M,
    ) -> Result<T>
    where
        T: Send + 'static,
        F: Future<Output = object_store::Result<T>> + Send + 'static,
        M: Fn() -> F,
    {
        self.retry
            .run_within(&*self.clock, &self.jitter, deadline, || {
                self.once(op, target, key, make())
            })
    }

    fn get_once(&self, key: &Key, op: Op) -> Result<Bytes> {
        let path = self.path(key, op)?;
        let store = Arc::clone(&self.store);
        self.once(op, key.as_str(), Some(key), async move {
            store.get(&path).await?.bytes().await
        })
    }

    fn size(&self, key: &Key, deadline: Option<Duration>) -> Result<u64> {
        let path = self.path(key, Op::GetRange)?;
        self.call(deadline, Op::GetRange, key.as_str(), Some(key), || {
            let (store, path) = (Arc::clone(&self.store), path.clone());
            async move {
                match store.head(&path).await {
                    Ok(meta) => Ok(meta.size),
                    Err(err) => Err(why_missing(&*store, &path, err).await),
                }
            }
        })
    }

    /// A range past the object's end, as SPEC §10.1 says: `ShortRead` with the bytes the object has from `start`.
    fn short_read(key: &Key, range: Range<u64>, size: u64) -> Error {
        Error::ShortRead {
            key: key.clone(),
            returned: size.saturating_sub(range.start),
            requested: range,
        }
    }

    /// A conditional write, `op`, refused (SPEC §10.1.2): the error says which provider and which option, and so does a
    /// warning, once per store and condition (a writer's loop would repeat it on every call).
    fn unsupported(&self, op: Op) -> Error {
        let reason = self.unsupported_reason(op);
        let warned = if op == Op::PutIfAbsent {
            &self.warned
        } else {
            &self.warned_swap
        };
        if !warned.swap(true, Ordering::Relaxed) {
            tracing::warn!(
                target: "persia_cloud",
                provider = %self.bucket.provider,
                "{op} is not supported: {reason}"
            );
        }
        Error::Unsupported { op, reason }
    }

    /// What the store's conditional update compares: GCS the generation, the others the `ETag`. `None` when the answer
    /// named none: GCS's `ETag` is no substitute, since an update naming it would lose every time.
    fn version(&self, e_tag: Option<String>, generation: Option<String>) -> Option<ObjectVersion> {
        let text = if self.generations { generation } else { e_tag };
        text.map(ObjectVersion::new)
    }

    /// One read of the object and its version, for `op`.
    fn versioned_once(&self, key: &Key, path: &Path, op: Op) -> Result<(Bytes, ObjectVersion)> {
        let (store, path) = (Arc::clone(&self.store), path.clone());
        let (data, e_tag, generation) = self
            .exchange(op, key, async move {
                let found = store.get(&path).await?;
                let (e_tag, generation) = (found.meta.e_tag.clone(), found.meta.version.clone());
                Ok((found.bytes().await?, e_tag, generation))
            })?
            .map_err(|err| errors::map(err, op, key.as_str(), Some(key), &self.bucket))?;
        let version = self.version(e_tag, generation).ok_or_else(|| Error::Io {
            op,
            target: key.as_str().to_owned(),
            source: io::Error::other("the answer names no version of the object"),
        })?;
        Ok((data, version))
    }

    /// One conditional update and, when another version is there, the read-back of SPEC §10.1.
    fn swap_once(
        &self,
        key: &Key,
        data: &Bytes,
        expected: &ObjectVersion,
        path: &Path,
    ) -> Result<ObjectVersion> {
        let (store, to, payload) = (
            Arc::clone(&self.store),
            path.clone(),
            PutPayload::from(data.clone()),
        );
        // Each provider's client takes the one it compares.
        let options = PutOptions::from(PutMode::Update(UpdateVersion {
            e_tag: Some(expected.as_str().to_owned()),
            version: Some(expected.as_str().to_owned()),
        }));
        let swapped = self.exchange(Op::PutIfVersion, key, async move {
            store.put_opts(&to, payload, options).await
        })?;
        match swapped {
            Ok(put) => {
                if let Some(version) = self.version(put.e_tag, put.version) {
                    return Ok(version);
                }
                // Done, but the answer does not say which version it made: read it.
            }
            // 412, and a 409 of a write still in flight: the object has another version, or had none.
            Err(
                object_store::Error::AlreadyExists { .. }
                | object_store::Error::Precondition { .. }
                | object_store::Error::NotModified { .. },
            ) => {}
            Err(err) if errors::status(&err) == Some(501) => {
                self.compare_and_swap.store(false, Ordering::Relaxed);
                return Err(self.unsupported(Op::PutIfVersion));
            }
            Err(err) => {
                return Err(errors::map(
                    err,
                    Op::PutIfVersion,
                    key.as_str(),
                    Some(key),
                    &self.bucket,
                ));
            }
        }
        let (found, version) = self.versioned_once(key, path, Op::PutIfVersion)?;
        if found == *data {
            return Ok(version);
        }
        if version == *expected {
            // Refused for a write in flight that left the object as it was (S3's 409): nothing to lose to yet.
            return Err(errors::transient(
                Op::PutIfVersion,
                key.as_str(),
                io::Error::other(
                    "the conditional update was refused, and the version is unchanged",
                ),
            ));
        }
        Err(Error::Conflict { key: key.clone() })
    }

    /// One conditional create and, on `AlreadyExists`, the read-back of SPEC §10.1.
    fn create_once(&self, key: &Key, data: &Bytes, path: &Path) -> Result<PutOutcome> {
        let (store, path, payload) = (
            Arc::clone(&self.store),
            path.clone(),
            PutPayload::from(data.clone()),
        );
        let options = PutOptions::from(PutMode::Create);
        let created = self
            .driver
            .run(async move { store.put_opts(&path, payload, options).await });
        match created {
            Ok(Ok(_)) => Ok(PutOutcome::Created),
            // 412 and 409, and GCS's and Azure's 304: the create found an object.
            Ok(Err(
                object_store::Error::AlreadyExists { .. }
                | object_store::Error::Precondition { .. }
                | object_store::Error::NotModified { .. },
            )) => {
                match self.get_once(key, Op::PutIfAbsent) {
                    Ok(found) if found == *data => Ok(PutOutcome::Created),
                    Ok(_) => Ok(PutOutcome::AlreadyExists),
                    // The create conflicted with a write still in flight (S3's 409 ConditionalRequestConflict), or
                    // the object it found is gone: nothing to resolve against yet, so the attempt is repeated.
                    Err(err) if err.kind() == ErrorKind::NotFound => Err(errors::transient(
                        Op::PutIfAbsent,
                        key.as_str(),
                        io::Error::other(format!(
                            "the conditional create found an object that a read did not ({err})"
                        )),
                    )),
                    Err(err) => Err(err),
                }
            }
            Ok(Err(err)) if errors::status(&err) == Some(501) => {
                // The endpoint does not implement it: the capability is withdrawn for the store's life, so a caller
                // that checks `capabilities()` picks another protocol (SPEC §10.1.2, Capabilities).
                self.conditional_put.store(false, Ordering::Relaxed);
                Err(self.unsupported(Op::PutIfAbsent))
            }
            Ok(Err(err)) => Err(errors::map(
                err,
                Op::PutIfAbsent,
                key.as_str(),
                None,
                &self.bucket,
            )),
            Err(stopped) => Err(errors::stopped(Op::PutIfAbsent, key.as_str(), stopped)),
        }
    }
}

/// `err`, or what a read of the same object says instead when `err` is a 404 whose response had no body to say whether
/// the object or its bucket is missing: a HEAD's, and Azure's Blob Batch, whose per-key answer the library keeps only as
/// text (SPEC §10.1.2, Errors). One more request, only for an object that is not there.
async fn why_missing(
    store: &dyn ObjectStore,
    path: &Path,
    err: object_store::Error,
) -> object_store::Error {
    // A 404 with a code already says it: Azure answers a whole batch with one when the container is missing.
    if !matches!(err, object_store::Error::NotFound { .. }) || errors::code(&err).is_some() {
        return err;
    }
    match store.get_range(path, 0..1).await {
        // The object is there by now, whole or empty (416): it was not when the first request asked.
        Ok(_) => err,
        Err(read) if errors::status(&read) == Some(416) => err,
        Err(read) => read,
    }
}

/// The endpoint as `Debug` shows it: redacted, and scrubbed of every configured secret, as `CloudOptions`' `Debug`
/// shows it (SPEC §10.1.2, Secrets).
fn shown_endpoint(options: &CloudOptions) -> Option<String> {
    options
        .endpoint
        .as_deref()
        .map(|endpoint| crate::secret::scrub(&redact(endpoint), options.secrets()))
}

/// Refuses an option that breaks its rule (SPEC §10.1.2, §10.3), before anything is read or built.
fn check(options: &CloudOptions) -> Result<(), OpenError> {
    for (option, value) in [
        ("connect_timeout", options.connect_timeout),
        ("idle_timeout", options.idle_timeout),
    ] {
        if !crate::options::TIMEOUT_RANGE.contains(&value) {
            return Err(OpenError::InvalidOption {
                option,
                reason: "a timeout is from 1 ms to 1 h",
            });
        }
    }
    if let Some(endpoint) = &options.endpoint
        && Endpoint::parse(endpoint).is_err()
    {
        return Err(OpenError::InvalidOption {
            option: "endpoint",
            reason: ENDPOINT_RULE,
        });
    }
    if let Some(credentials) = &options.credentials
        && credentials.session_token.is_some()
        && credentials.provider() != CloudProvider::S3
    {
        return Err(OpenError::InvalidOption {
            option: "credentials",
            reason: "a session token goes only with Credentials::aws_keys",
        });
    }
    if let Some(proxy) = &options.proxy
        && let Err(reason) = proxy.check()
    {
        return Err(OpenError::InvalidOption {
            option: "proxy",
            reason,
        });
    }
    Ok(())
}

/// The credential step of the store's provider (SPEC §10.3).
enum Plan {
    S3(S3Plan),
    /// `None`: unsigned requests (this crate's tests), which need no credentials.
    Gcs(Option<GcsPlan>),
    Azure(AzurePlan),
}

impl Plan {
    fn resolve(
        url: &CloudUrl,
        options: &CloudOptions,
        environment: &Environment,
    ) -> Result<Self, OpenError> {
        let config = |refusal: Refusal| OpenError::Config {
            url: url.to_string(),
            reason: refusal.into_reason(),
        };
        let credentials = options.credentials.as_ref();
        match url.provider() {
            CloudProvider::S3 => {
                S3Plan::resolve(environment, credentials, options.region.as_deref())
                    .map(Self::S3)
                    .map_err(config)
            }
            CloudProvider::Gcs if options.skip_signature => Ok(Self::Gcs(None)),
            CloudProvider::Gcs => {
                // What a file's type could quote is scrubbed of every configured secret (SPEC §10.1.2, Secrets).
                let mut secrets = options.secrets();
                secrets.extend(environment.values());
                GcsPlan::resolve(environment, credentials, &secrets)
                    .map(|plan| Self::Gcs(Some(plan)))
                    .map_err(config)
            }
            CloudProvider::Azure => AzurePlan::resolve(environment, credentials)
                .map(Self::Azure)
                .map_err(config),
            provider => Err(OpenError::Provider {
                url: url.to_string(),
                provider,
            }),
        }
    }

    fn hosts(&self) -> Vec<String> {
        match self {
            Self::S3(plan) => plan.hosts(),
            // Google's OAuth endpoint is an internet host, and the metadata server's is the library's to pick (SPEC
            // §10.3, "Read by the libraries"): only the default metadata hosts, excluded for every store, stay direct.
            Self::Gcs(_) => Vec::new(),
            Self::Azure(plan) => plan.hosts(),
        }
    }

    fn describe(&self) -> String {
        match self {
            Self::S3(plan) => plan.describe().to_owned(),
            Self::Gcs(plan) => plan
                .as_ref()
                .map_or_else(|| "none (unsigned)".to_owned(), GcsPlan::describe),
            Self::Azure(plan) => plan.describe().to_owned(),
        }
    }
}

/// The provider's store for `url`, with Persia's HTTP client, the library's retries off (ADR-0078 decision 5) and the
/// credential step of `plan` only.
fn build(
    url: &CloudUrl,
    options: &CloudOptions,
    plan: &Plan,
    connector: Connector,
) -> Result<Arc<dyn ObjectStore>, OpenError> {
    // The library's error can quote a key file or a credential (a base64 error shows a byte of an access key): it is
    // dropped, and the reason says what was being built (SPEC §10.1.2, Errors).
    let config = |_: object_store::Error| OpenError::Config {
        url: url.to_string(),
        reason: format!(
            "the {} library refused the configuration (credentials: {})",
            url.provider(),
            plan.describe()
        ),
    };
    let retry = RetryConfig {
        max_retries: 0,
        retry_timeout: Duration::ZERO,
        ..RetryConfig::default()
    };
    // No connect timeout here: the connector applies the store's, and only the library's metadata clients ask for
    // their 1 s (SPEC §10.1.2).
    let client = ClientOptions::new()
        .with_allow_http(options.allow_http)
        .with_connect_timeout_disabled();
    let store: Arc<dyn ObjectStore> = match plan {
        Plan::S3(plan) => {
            let mut builder = plan.apply(
                AmazonS3Builder::new()
                    .with_bucket_name(url.bucket())
                    // One DELETE per key: the bulk call reports a failed key in a 200 body (never retried here),
                    // and some S3-compatible stores lack it (SPEC §10.1.2).
                    .with_disable_bulk_delete(true)
                    .with_http_connector(connector)
                    .with_retry(retry)
                    .with_client_options(client)
                    .with_skip_signature(options.skip_signature),
            );
            if let Some(endpoint) = &options.endpoint {
                builder = builder.with_endpoint(endpoint);
            }
            Arc::new(builder.build().map_err(config)?)
        }
        Plan::Gcs(plan) => {
            let builder = GoogleCloudStorageBuilder::new()
                .with_bucket_name(url.bucket())
                .with_disable_bulk_delete(true)
                .with_http_connector(connector)
                .with_retry(retry)
                .with_client_options(client)
                .with_skip_signature(options.skip_signature);
            let builder = match plan {
                Some(plan) => plan.apply(builder, options.endpoint.as_deref()),
                // Unsigned requests need no credentials: without these the library would still read the gcloud
                // application default credentials file under the process's `$HOME`.
                None => builder
                    .with_base_url(options.endpoint.as_deref().unwrap_or(GCS_BASE_URL))
                    .with_credentials(Arc::new(StaticCredentialProvider::new(GcpCredential {
                        bearer: String::new(),
                    }))),
            };
            Arc::new(builder.build().map_err(config)?)
        }
        Plan::Azure(plan) => {
            let mut builder = plan.apply(
                MicrosoftAzureBuilder::new()
                    .with_account(url.account().unwrap_or_default())
                    .with_container_name(url.bucket())
                    .with_http_connector(connector)
                    .with_retry(retry)
                    .with_client_options(client)
                    .with_skip_signature(options.skip_signature),
            );
            if let Some(endpoint) = &options.endpoint {
                builder = builder.with_endpoint(endpoint.clone());
            }
            Arc::new(builder.build().map_err(config)?)
        }
    };
    Ok(store)
}

impl Storage for CloudStorage {
    fn get_range(&self, key: &Key, range: Range<u64>) -> Result<ByteSource> {
        check_range(key, &range)?;
        // One deadline for the whole call, its size request included (SPEC §10.1).
        let deadline = self.deadline();
        if range.is_empty() {
            // No request reads nothing; the object's size says whether the empty range lies inside it.
            let size = self.size(key, deadline)?;
            if range.start > size {
                return Err(Self::short_read(key, range, size));
            }
            return range_source(key, range, Bytes::new());
        }
        let path = self.path(key, Op::GetRange)?;
        let read = self.call(deadline, Op::GetRange, key.as_str(), Some(key), || {
            let (store, path, range) = (Arc::clone(&self.store), path.clone(), range.clone());
            async move { store.get_range(&path, range).await }
        });
        match read {
            Ok(bytes) => range_source(key, range, bytes),
            // A range the store refuses (416, or out of bounds) is one past the end, which is corruption (SPEC §10.1):
            // the size tells.
            Err(err) if err.kind() == ErrorKind::Io && !errors::is_missing_bucket(&err) => {
                match self.size(key, deadline) {
                    Ok(size) if range.end > size => Err(Self::short_read(key, range, size)),
                    _ => Err(err),
                }
            }
            Err(err) => Err(err),
        }
    }

    fn get(&self, key: &Key) -> Result<Bytes> {
        let path = self.path(key, Op::Get)?;
        self.call(self.deadline(), Op::Get, key.as_str(), Some(key), || {
            let (store, path) = (Arc::clone(&self.store), path.clone());
            async move { store.get(&path).await?.bytes().await }
        })
    }

    fn put(&self, key: &Key, data: Bytes) -> Result<()> {
        let path = self.path(key, Op::Put)?;
        self.call(self.deadline(), Op::Put, key.as_str(), None, || {
            let (store, path, payload) = (
                Arc::clone(&self.store),
                path.clone(),
                PutPayload::from(data.clone()),
            );
            async move { store.put(&path, payload).await.map(drop) }
        })
    }

    fn put_if_absent(&self, key: &Key, data: Bytes) -> Result<PutOutcome> {
        if !self.conditional_put.load(Ordering::Relaxed) {
            return Err(self.unsupported(Op::PutIfAbsent));
        }
        let path = self.path(key, Op::PutIfAbsent)?;
        self.retry
            .run_within(&*self.clock, &self.jitter, self.deadline(), || {
                self.create_once(key, &data, &path)
            })
    }

    fn get_versioned(&self, key: &Key) -> Result<(Bytes, ObjectVersion)> {
        if !self.compare_and_swap.load(Ordering::Relaxed) {
            return Err(self.unsupported(Op::GetVersioned));
        }
        let path = self.path(key, Op::GetVersioned)?;
        self.retry
            .run_within(&*self.clock, &self.jitter, self.swap_deadline(), || {
                self.versioned_once(key, &path, Op::GetVersioned)
            })
    }

    fn put_if_version(
        &self,
        key: &Key,
        data: Bytes,
        expected: &ObjectVersion,
    ) -> Result<ObjectVersion> {
        if !self.compare_and_swap.load(Ordering::Relaxed) {
            return Err(self.unsupported(Op::PutIfVersion));
        }
        let path = self.path(key, Op::PutIfVersion)?;
        self.retry
            .run_within(&*self.clock, &self.jitter, self.swap_deadline(), || {
                self.swap_once(key, &data, expected, &path)
            })
    }

    fn list(&self, prefix: &KeyPrefix) -> Result<Vec<ObjectMeta>> {
        // SPEC §10.1: a prefix matches by plain bytes. object_store lists by directory, so list the directory part
        // of the whole prefix and keep the names that start with all of it, descending only where names can.
        let whole = match &self.root {
            Some(root) => format!("{root}/{prefix}"),
            None => prefix.as_str().to_owned(),
        };
        let dir = whole
            .rfind('/')
            .map_or("", |slash| whole.get(..slash).unwrap_or(""));
        let start = if dir.is_empty() {
            None
        } else {
            Some(Path::parse(dir).map_err(|_| Error::Io {
                op: Op::List,
                target: prefix.as_str().to_owned(),
                source: io::Error::new(io::ErrorKind::InvalidInput, NOT_A_NAME),
            })?)
        };
        let found = self.call(self.deadline(), Op::List, prefix.as_str(), None, || {
            let (store, start, whole) = (Arc::clone(&self.store), start.clone(), whole.clone());
            async move {
                let mut found = Vec::new();
                let mut dirs = vec![start];
                while let Some(dir) = dirs.pop() {
                    let listed = store.list_with_delimiter(dir.as_ref()).await?;
                    found.extend(
                        listed
                            .objects
                            .into_iter()
                            .filter(|meta| meta.location.as_ref().starts_with(&whole)),
                    );
                    let depth = dir.as_ref().map_or(0, |dir| dir.as_ref().len());
                    for sub in listed.common_prefixes {
                        let sub_dir = format!("{}/", sub.as_ref());
                        // Only ever deeper, whatever the server names: the descent ends.
                        if sub.as_ref().len() > depth
                            && (sub_dir.starts_with(&whole) || whole.starts_with(&sub_dir))
                        {
                            dirs.push(Some(sub));
                        }
                    }
                }
                Ok(found)
            }
        })?;
        let skip = self
            .root
            .as_ref()
            .map_or(0, |root| root.as_str().len().saturating_add(1));
        let mut metas: Vec<ObjectMeta> = found
            .into_iter()
            .filter_map(|meta| {
                // A name that is not a valid key once the prefix is taken off was not written by Persia: skipped.
                let key = Key::new(meta.location.as_ref().get(skip..)?).ok()?;
                Some(ObjectMeta {
                    key,
                    size: meta.size,
                    last_modified: Some(SystemTime::from(meta.last_modified)),
                })
            })
            .collect();
        metas.sort_by(|a, b| a.key.cmp(&b.key));
        Ok(metas)
    }

    fn delete(&self, key: &Key) -> Result<()> {
        let path = self.path(key, Op::Delete)?;
        let deleted = self.call(self.deadline(), Op::Delete, key.as_str(), Some(key), || {
            let (store, path) = (Arc::clone(&self.store), path.clone());
            let batched = self.bucket.provider == CloudProvider::Azure;
            async move {
                match store.delete(&path).await {
                    Err(err) if batched => Err(why_missing(&*store, &path, err).await),
                    other => other,
                }
            }
        });
        match deleted {
            Err(err) if err.kind() == ErrorKind::NotFound => Ok(()),
            other => other,
        }
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            conditional_put: self.conditional_put.load(Ordering::Relaxed),
            compare_and_swap: self.compare_and_swap.load(Ordering::Relaxed),
            // S3, GCS and Azure list read-after-write (SPEC §10.1.2).
            strong_list: true,
            append: false,
        }
    }

    fn unsupported_reason(&self, op: Op) -> Cow<'static, str> {
        let (unclaimed, refused, option) = match op {
            Op::PutIfAbsent => (
                self.unclaimed,
                "the endpoint answered 501 (not implemented) to a conditional create",
                "conditional_put",
            ),
            Op::GetVersioned | Op::PutIfVersion => (
                self.unclaimed_swap,
                "the endpoint answered 501 (not implemented) to a conditional update",
                "compare_and_swap",
            ),
            _ => return Cow::Borrowed("the provider's library does not implement it"),
        };
        Cow::Owned(format!(
            "{}: {} (CloudOptions::{option})",
            self.bucket.provider,
            unclaimed.unwrap_or(refused)
        ))
    }
}

/// Shows the provider's store by its name (its `Display`: the bucket, or the account and container; never its `Debug`,
/// which would show the credential provider), the credential step, the endpoint and the proxies without a secret (SPEC
/// §10.1.2, Secrets).
impl fmt::Debug for CloudStorage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CloudStorage")
            .field("store", &self.store.to_string())
            .field("credentials", &self.shown.credentials)
            .field("endpoint", &self.shown.endpoint)
            .field("proxy", &self.shown.proxy)
            .field("root", &self.root)
            .field(
                "conditional_put",
                &self.conditional_put.load(Ordering::Relaxed),
            )
            .field(
                "compare_and_swap",
                &self.compare_and_swap.load(Ordering::Relaxed),
            )
            .field("retry", &self.retry)
            .field("request_budget", &self.budget)
            .finish_non_exhaustive()
    }
}
