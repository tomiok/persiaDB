//! [`CloudStorage`]: the `Storage` of SPEC §10.1 over `object_store`, on the store's own I/O thread (SPEC §10.1.2).

use std::fmt;
use std::future::Future;
use std::io;
use std::ops::Range;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use bytes::Bytes;
use object_store::aws::AmazonS3Builder;
use object_store::azure::MicrosoftAzureBuilder;
use object_store::gcp::{GcpCredential, GoogleCloudStorageBuilder};
use object_store::memory::InMemory;
use object_store::path::Path;
use object_store::{
    ClientOptions, ObjectStore, ObjectStoreExt, PutMode, PutOptions, PutPayload, RetryConfig,
    StaticCredentialProvider,
};

use persia_storage::retry::{Clock, Jitter, RetryPolicy};
use persia_storage::{
    ByteSource, Capabilities, CloudProvider, CloudUrl, Error, ErrorKind, InvalidKey, Key,
    KeyDefect, KeyPrefix, ObjectMeta, Op, PutOutcome, Result, Storage, check_range, range_source,
};

use crate::driver::Driver;
use crate::errors;
use crate::http::Connector;
use crate::options::CloudOptions;

/// The longest object name S3 and GCS accept, in bytes (Azure's limit, 1024 characters, is no shorter).
const MAX_NAME_LEN: usize = 1024;

/// A store could not be opened.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum OpenError {
    /// The provider's library refused the URL or the options (an endpoint it cannot parse, say).
    #[error("cannot open {url}: {source}")]
    Config {
        /// The URL, in its canonical text.
        url: String,
        /// Why.
        source: Box<dyn std::error::Error + Send + Sync>,
    },
    /// The provider of the URL has no backend in this build.
    #[error("{url}: no backend of this build opens {provider} URLs")]
    Provider {
        /// The URL, in its canonical text.
        url: String,
        /// Its provider.
        provider: CloudProvider,
    },
    /// An option is out of its range (SPEC §10.1.2): a timeout below 1 ms or above 1 h.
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
    provider: CloudProvider,
    /// Whether `CloudOptions::endpoint` replaced the provider's endpoint.
    overridden: bool,
    conditional_put: bool,
    retry: RetryPolicy,
    budget: Option<Duration>,
    clock: Arc<dyn Clock>,
    jitter: Arc<Jitter>,
}

impl CloudStorage {
    /// Opens the store `url` names with `options`. No request is made: the first call makes one, and credentials are
    /// found then (ROADMAP 12.1.3).
    /// One exception, the provider library's: a GCS store with signing on reads the gcloud application default
    /// credentials file now when it exists, and one it cannot use fails the open (`OpenError::Config`; SPEC §10.1.2).
    ///
    /// Its HTTP client installs rustls's ring crypto provider as the process default when none is installed: a later
    /// `install_default` elsewhere in the process then returns an error, and a provider the process installed first is
    /// the one the store's TLS uses (SPEC §10.1.2).
    ///
    /// # Errors
    /// [`OpenError`]: the provider's library refused the URL or the options, or the I/O thread could not start.
    pub fn open(url: &CloudUrl, options: CloudOptions) -> Result<Self, OpenError> {
        let store = build(url, &options)?;
        Self::with_store(url, options, store)
    }

    /// The same store over an in-memory stand-in for the provider: every path of this crate but the HTTP requests
    /// (the I/O thread, the key layout, the retries and the error mapping), for tests. Nothing is kept after the drop.
    ///
    /// # Errors
    /// [`OpenError::Thread`]: the I/O thread could not start.
    pub fn in_memory(url: &CloudUrl, options: CloudOptions) -> Result<Self, OpenError> {
        Self::with_store(url, options, Arc::new(InMemory::new()))
    }

    fn with_store(
        url: &CloudUrl,
        options: CloudOptions,
        store: Arc<dyn ObjectStore>,
    ) -> Result<Self, OpenError> {
        check(&options)?;
        Ok(Self {
            driver: Driver::start().map_err(OpenError::Thread)?,
            store,
            root: url.prefix().cloned(),
            provider: url.provider(),
            overridden: options.endpoint.is_some(),
            conditional_put: options.claims_conditional_put(),
            retry: options.retry,
            budget: options.request_budget,
            clock: options.clock,
            jitter: options.jitter,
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
        Path::parse(name).map_err(|e| Error::Io {
            op,
            target: key.as_str().to_owned(),
            source: io::Error::new(io::ErrorKind::InvalidInput, e),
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
            Ok(Err(err)) => Err(errors::map(err, op, target, key)),
            Err(stopped) => Err(errors::stopped(op, target, stopped)),
        }
    }

    /// The request budget's deadline for a call starting now (SPEC §10.1); `None` when unlimited.
    fn deadline(&self) -> Option<Duration> {
        persia_storage::retry::deadline(&*self.clock, self.budget)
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
            async move { Ok(store.head(&path).await?.size) }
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

    /// `put_if_absent` refused (SPEC §10.1.2): the error carries no reason until ROADMAP 12.1.7, so a warning names
    /// the provider and the option.
    fn unsupported_create(&self, why: &str) -> Error {
        tracing::warn!(
            target: "persia_cloud",
            provider = %self.provider,
            "put_if_absent is not supported: {why} (CloudOptions::conditional_put)"
        );
        Error::Unsupported {
            op: Op::PutIfAbsent,
        }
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
                Err(self.unsupported_create(&format!(
                    "the {} endpoint answered 501 (not implemented) to a conditional create",
                    self.provider
                )))
            }
            Ok(Err(err)) => Err(errors::map(err, Op::PutIfAbsent, key.as_str(), Some(key))),
            Err(stopped) => Err(errors::stopped(Op::PutIfAbsent, key.as_str(), stopped)),
        }
    }
}

/// Refuses an option out of its range (SPEC §10.1.2).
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
    Ok(())
}

/// The provider's store for `url`, with Persia's HTTP client and the library's retries off (ADR-0078 decision 5).
fn build(url: &CloudUrl, options: &CloudOptions) -> Result<Arc<dyn ObjectStore>, OpenError> {
    let config = |source: object_store::Error| OpenError::Config {
        url: url.to_string(),
        source: Box::new(source),
    };
    let connector = Connector::new(options);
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
    let store: Arc<dyn ObjectStore> = match url.provider() {
        CloudProvider::S3 => {
            let mut builder = AmazonS3Builder::new()
                .with_bucket_name(url.bucket())
                // One DELETE per key: the bulk call reports a failed key in a 200 body (never retried here),
                // and some S3-compatible stores lack it (SPEC §10.1.2).
                .with_disable_bulk_delete(true)
                .with_http_connector(connector)
                .with_retry(retry)
                .with_client_options(client)
                .with_skip_signature(options.skip_signature);
            if let Some(region) = &options.region {
                builder = builder.with_region(region);
            }
            if let Some(endpoint) = &options.endpoint {
                builder = builder.with_endpoint(endpoint);
            }
            Arc::new(builder.build().map_err(config)?)
        }
        CloudProvider::Gcs => {
            let mut builder = GoogleCloudStorageBuilder::new()
                .with_bucket_name(url.bucket())
                .with_disable_bulk_delete(true)
                .with_http_connector(connector)
                .with_retry(retry)
                .with_client_options(client)
                .with_skip_signature(options.skip_signature);
            if let Some(endpoint) = &options.endpoint {
                builder = builder.with_base_url(endpoint);
            }
            if options.skip_signature {
                // Unsigned requests need no credentials: without these the library would still read the gcloud
                // application default credentials file, and fail the open on one it cannot use.
                builder = builder.with_credentials(Arc::new(StaticCredentialProvider::new(
                    GcpCredential {
                        bearer: String::new(),
                    },
                )));
            }
            Arc::new(builder.build().map_err(config)?)
        }
        CloudProvider::Azure => {
            let mut builder = MicrosoftAzureBuilder::new()
                .with_account(url.account().unwrap_or_default())
                .with_container_name(url.bucket())
                .with_http_connector(connector)
                .with_retry(retry)
                .with_client_options(client)
                .with_skip_signature(options.skip_signature);
            if let Some(endpoint) = &options.endpoint {
                builder = builder.with_endpoint(endpoint.clone());
            }
            Arc::new(builder.build().map_err(config)?)
        }
        provider => {
            return Err(OpenError::Provider {
                url: url.to_string(),
                provider,
            });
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
            Err(err) if err.kind() == ErrorKind::Io => match self.size(key, deadline) {
                Ok(size) if range.end > size => Err(Self::short_read(key, range, size)),
                _ => Err(err),
            },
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
        self.call(self.deadline(), Op::Put, key.as_str(), Some(key), || {
            let (store, path, payload) = (
                Arc::clone(&self.store),
                path.clone(),
                PutPayload::from(data.clone()),
            );
            async move { store.put(&path, payload).await.map(drop) }
        })
    }

    fn put_if_absent(&self, key: &Key, data: Bytes) -> Result<PutOutcome> {
        if !self.conditional_put {
            let why = if self.overridden {
                "an overridden endpoint claims no atomic conditional create unless conditional_put(true) says so"
            } else {
                "conditional_put(false) turned it off"
            };
            return Err(self.unsupported_create(why));
        }
        let path = self.path(key, Op::PutIfAbsent)?;
        self.retry
            .run_within(&*self.clock, &self.jitter, self.deadline(), || {
                self.create_once(key, &data, &path)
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
            Some(Path::parse(dir).map_err(|e| Error::Io {
                op: Op::List,
                target: prefix.as_str().to_owned(),
                source: io::Error::new(io::ErrorKind::InvalidInput, e),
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
                    for sub in listed.common_prefixes {
                        let sub_dir = format!("{}/", sub.as_ref());
                        if sub_dir.starts_with(&whole) || whole.starts_with(&sub_dir) {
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
            async move { store.delete(&path).await }
        });
        match deleted {
            Err(err) if err.kind() == ErrorKind::NotFound => Ok(()),
            other => other,
        }
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            conditional_put: self.conditional_put,
            // S3, GCS and Azure list read-after-write (SPEC §10.1.2).
            strong_list: true,
            append: false,
        }
    }
}

impl fmt::Debug for CloudStorage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CloudStorage")
            .field("store", &self.store.to_string())
            .field("root", &self.root)
            .field("conditional_put", &self.conditional_put)
            .field("retry", &self.retry)
            .field("request_budget", &self.budget)
            .finish_non_exhaustive()
    }
}
