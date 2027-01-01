//! What a [`CloudStorage`](crate::CloudStorage) is opened with, beside its URL (SPEC §10.1.2, §10.3).

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use persia_storage::retry::{Clock, Jitter, RetryPolicy, SystemClock};

use crate::credentials::Credentials;
use crate::endpoint::redact;
use crate::environment::Environment;
use crate::proxy::Proxy;
use crate::secret::scrub;

/// The default of [`CloudOptions::connect_timeout`] (SPEC §10.1.2).
pub(crate) const DEFAULT_CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
/// The default of [`CloudOptions::idle_timeout`] (SPEC §10.1.2).
pub(crate) const DEFAULT_IDLE_TIMEOUT: Duration = Duration::from_secs(30);
/// The shortest and longest timeout an option takes (SPEC §10.1.2): a zero one would fail every request, and a longer
/// one than an hour is a hang.
pub(crate) const TIMEOUT_RANGE: std::ops::RangeInclusive<Duration> =
    Duration::from_millis(1)..=Duration::from_secs(3600);
/// How long a pooled connection may sit idle before the client drops it: below the providers' own idle closes (S3 closes
/// after about 20 s), so a request rarely meets a connection the server closed first, which fails it (SPEC §10.1.2).
pub(crate) const POOL_IDLE_TIMEOUT: Duration = Duration::from_secs(15);

/// Options of [`CloudStorage::open`](crate::CloudStorage::open). Every one is optional: with none, a store uses the
/// provider's own endpoint over HTTPS and Persia's retry policy (SPEC §10.1).
///
/// A store reads its configuration from an [`Environment`]: a snapshot of the process environment taken when it is
/// opened, unless [`environment`](Self::environment) gives one (SPEC §10.3). From it the store finds its credentials,
/// with each provider's chain (keys in the environment, web identity, a container or task role, workload identity,
/// the instance metadata, ...), unless [`credentials`](Self::credentials) gives them, and its proxy, unless
/// [`proxy`](Self::proxy) names one. Only the variables SPEC §10.3 lists are read, and they reach the provider's
/// library as explicit settings; what the libraries still read from the process themselves is listed there too.
///
/// Its `Debug` shows the credentials' kind, the environment's variable names, and the endpoint and proxy without
/// their user information, query or fragment: never a secret (SPEC §10.1.2, Secrets).
///
/// ```
/// use persia_cloud::{CloudOptions, Credentials, Environment};
///
/// let options = CloudOptions::new()
///     .endpoint("http://127.0.0.1:9000") // `MinIO`
///     .allow_http(true)
///     .conditional_put(true) // this endpoint honours If-None-Match
///     .credentials(Credentials::aws_keys("FAKE-AKID", "FAKE-SECRET"))
///     .environment(Environment::empty()); // read nothing from the process
/// assert!(!format!("{options:?}").contains("FAKE-SECRET"));
/// ```
#[derive(Clone)]
pub struct CloudOptions {
    pub(crate) endpoint: Option<String>,
    pub(crate) region: Option<String>,
    pub(crate) allow_http: bool,
    pub(crate) conditional_put: Option<bool>,
    pub(crate) compare_and_swap: Option<bool>,
    pub(crate) skip_signature: bool,
    pub(crate) retry: RetryPolicy,
    pub(crate) request_budget: Option<Duration>,
    pub(crate) connect_timeout: Duration,
    pub(crate) idle_timeout: Duration,
    pub(crate) tcp_user_timeout: bool,
    pub(crate) clock: Arc<dyn Clock>,
    pub(crate) jitter: Arc<Jitter>,
    pub(crate) credentials: Option<Credentials>,
    pub(crate) environment: Option<Environment>,
    pub(crate) proxy: Option<Proxy>,
}

impl Default for CloudOptions {
    fn default() -> Self {
        Self::new()
    }
}

impl CloudOptions {
    /// No endpoint override, HTTPS only, the default [`RetryPolicy`] on the system clock with jitter seeded from
    /// entropy.
    pub fn new() -> Self {
        Self {
            endpoint: None,
            region: None,
            allow_http: false,
            conditional_put: None,
            compare_and_swap: None,
            skip_signature: false,
            retry: RetryPolicy::default(),
            request_budget: None,
            connect_timeout: DEFAULT_CONNECT_TIMEOUT,
            idle_timeout: DEFAULT_IDLE_TIMEOUT,
            tcp_user_timeout: true,
            clock: Arc::new(SystemClock),
            jitter: Arc::new(Jitter::from_entropy()),
            credentials: None,
            environment: None,
            proxy: None,
        }
    }

    /// Sends requests to `endpoint` instead of the provider's (`MinIO`, a gateway, an emulator: SPEC §10.3), written
    /// `http(s)://host[:port][/path]`: user information, a query or a fragment fails the open. An overridden endpoint
    /// claims no `conditional_put` unless [`conditional_put`](Self::conditional_put) says so.
    #[must_use]
    pub fn endpoint(mut self, endpoint: impl Into<String>) -> Self {
        self.endpoint = Some(endpoint.into());
        self
    }

    /// The region (S3). Without it, S3 uses `AWS_REGION`, else `AWS_DEFAULT_REGION` from the store's environment,
    /// else `us-east-1` (SPEC §10.3).
    #[must_use]
    pub fn region(mut self, region: impl Into<String>) -> Self {
        self.region = Some(region.into());
        self
    }

    /// Explicit credentials, which replace the provider's chain (SPEC §10.3). Credentials of another provider than
    /// the URL's fail the open.
    #[must_use]
    pub fn credentials(mut self, credentials: Credentials) -> Self {
        self.credentials = Some(credentials);
        self
    }

    /// The environment the store reads its configuration from, instead of a snapshot of the process environment
    /// taken when the store is opened (SPEC §10.3). A test passes [`Environment::empty`] with its own variables.
    #[must_use]
    pub fn environment(mut self, environment: Environment) -> Self {
        self.environment = Some(environment);
        self
    }

    /// The proxy every request goes through, or [`Proxy::none`], instead of the one the store's environment names
    /// (SPEC §10.3). The default instance metadata hosts, and the container and identity endpoints the store's
    /// environment names, never go through a proxy; a GCE metadata host the provider library takes from the process
    /// (`GCE_METADATA_HOST`) does, until ROADMAP 12.1.22.
    #[must_use]
    pub fn proxy(mut self, proxy: Proxy) -> Self {
        self.proxy = Some(proxy);
        self
    }

    /// Allows `http://` endpoints (an emulator). Off by default: requests use HTTPS only.
    #[must_use]
    pub fn allow_http(mut self, allow: bool) -> Self {
        self.allow_http = allow;
        self
    }

    /// Whether the endpoint makes a conditional create atomic (`If-None-Match: *`, GCS's
    /// `x-goog-if-generation-match: 0`), the commit primitive (SPEC §10.4). The providers' own endpoints do, and it is
    /// claimed for them unless this says `false`. An overridden endpoint claims it only when this says `true`, and
    /// that claim is trusted: a store that ignores the condition would let two writers both see `Created` (SPEC
    /// §10.1.2; a probe is ROADMAP 12.1.29).
    /// Without it, or when the endpoint answers a conditional create with 501, `put_if_absent` is `Unsupported`, and a
    /// warning names the provider and this option.
    #[must_use]
    pub fn conditional_put(mut self, honoured: bool) -> Self {
        self.conditional_put = Some(honoured);
        self
    }

    /// Whether the endpoint replaces an object only while it has the version the request names (`If-Match` with the
    /// `ETag`, GCS's `x-goog-if-generation-match`): what the writer lease changes by (SPEC §11.3). Claimed as
    /// [`conditional_put`](Self::conditional_put) is, and apart from it, since a store can honour one and ignore the
    /// other: for the providers' own endpoints unless this says `false`, for an overridden one only when this says
    /// `true`. That claim is trusted: on a store that ignores the condition two writers can take the same fence token,
    /// and then each can lose what the other commits.
    /// Without it, or when the endpoint answers a conditional update with 501, `get_versioned` and `put_if_version` are
    /// `Unsupported`, and a warning names the provider and this option.
    #[must_use]
    pub fn compare_and_swap(mut self, honoured: bool) -> Self {
        self.compare_and_swap = Some(honoured);
        self
    }

    /// The retry policy for `Transient` failures (SPEC §10.1). The store makes no other retry.
    #[must_use]
    pub fn retry(mut self, policy: RetryPolicy) -> Self {
        self.retry = policy;
        self
    }

    /// The request budget (SPEC §10.1): no retry of a call starts after `budget` has passed since the call began, on the
    /// clock's monotonic time. The first attempt always runs and an attempt in progress is never cut, so a call can last
    /// its budget plus the attempt in flight of each retry loop it runs (a `get_range` whose range is refused also
    /// asks the object's size). Unlimited unless set: the retry policy's `max_attempts` is then the bound.
    #[must_use]
    pub fn request_budget(mut self, budget: Duration) -> Self {
        self.request_budget = Some(budget);
        self
    }

    /// The time to open a connection, its name resolution, TLS handshake and proxy tunnel included (SPEC §10.1.2):
    /// default 5 s, from 1 ms to 1 h (another value fails the open). A connection is never given longer than the idle
    /// timeout, and the credential clients that read the instance metadata endpoints get at most 1 s.
    #[must_use]
    pub fn connect_timeout(mut self, timeout: Duration) -> Self {
        self.connect_timeout = timeout;
        self
    }

    /// How long a request may make no progress, in either direction, before it fails `Transient` (SPEC §10.1.2):
    /// default 30 s, from 1 ms to 1 h (another value fails the open). Progress is the HTTP stack taking the next piece
    /// (at most 64 KiB) of the request body, the response headers arriving, or a piece of the response body arriving.
    /// No limit applies to a whole request: a transfer that keeps moving is never cut off.
    #[must_use]
    pub fn idle_timeout(mut self, timeout: Duration) -> Self {
        self.idle_timeout = timeout;
        self
    }

    /// Whether a connection sets `TCP_USER_TIMEOUT` to the idle timeout on Linux (on by default, SPEC §10.1.2). Off
    /// only for this crate's tests, so a stalled upload proves the idle timeout fired, not the kernel.
    #[doc(hidden)]
    #[must_use]
    pub fn tcp_user_timeout(mut self, on: bool) -> Self {
        self.tcp_user_timeout = on;
        self
    }

    /// The clock the retry policy sleeps on (tests inject a manual one).
    #[must_use]
    pub fn clock(mut self, clock: Arc<dyn Clock>) -> Self {
        self.clock = clock;
        self
    }

    /// The seed of the retry jitter, so a schedule is reproducible (SPEC §10.1).
    #[must_use]
    pub fn jitter_seed(mut self, seed: u64) -> Self {
        self.jitter = Arc::new(Jitter::new(seed));
        self
    }

    /// Unsigned requests, for this crate's tests against a scripted server (a public anonymous credential is ROADMAP 12.1.28).
    #[doc(hidden)]
    #[must_use]
    pub fn skip_signature(mut self, skip: bool) -> Self {
        self.skip_signature = skip;
        self
    }

    /// Whether `put_if_absent` is atomic on this store (ADR-0078 decision 8).
    pub(crate) fn claims_conditional_put(&self) -> bool {
        self.conditional_put.unwrap_or(self.endpoint.is_none())
    }

    /// Whether `put_if_version` is atomic on this store (ADR-0083).
    pub(crate) fn claims_compare_and_swap(&self) -> bool {
        self.compare_and_swap.unwrap_or(self.endpoint.is_none())
    }

    /// Every secret the options hold, and the values of their environment, for scrubbing what `Debug` shows.
    pub(crate) fn secrets(&self) -> Vec<&str> {
        let mut secrets: Vec<&str> = self
            .credentials
            .as_ref()
            .map_or_default(Credentials::secrets);
        secrets.extend(self.proxy.as_ref().and_then(Proxy::secret));
        secrets.extend(self.environment.iter().flat_map(Environment::values));
        secrets
    }
}

/// Shows the credentials' kind, the environment's variable names, and the endpoint without its user information, query
/// or fragment: never a secret (SPEC §10.1.2, Secrets).
impl fmt::Debug for CloudOptions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let endpoint = self
            .endpoint
            .as_deref()
            .map(|endpoint| scrub(&redact(endpoint), self.secrets()));
        f.debug_struct("CloudOptions")
            .field("endpoint", &endpoint)
            .field("region", &self.region)
            .field("credentials", &self.credentials)
            .field("environment", &self.environment)
            .field("proxy", &self.proxy)
            .field("allow_http", &self.allow_http)
            .field("conditional_put", &self.conditional_put)
            .field("compare_and_swap", &self.compare_and_swap)
            .field("skip_signature", &self.skip_signature)
            .field("retry", &self.retry)
            .field("request_budget", &self.request_budget)
            .field("connect_timeout", &self.connect_timeout)
            .field("idle_timeout", &self.idle_timeout)
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conditional_put_is_claimed_for_providers_and_only_on_request_elsewhere() {
        assert!(CloudOptions::new().claims_conditional_put());
        assert!(
            !CloudOptions::new()
                .conditional_put(false)
                .claims_conditional_put()
        );
        let overridden = CloudOptions::new().endpoint("http://127.0.0.1:9000");
        assert!(!overridden.claims_conditional_put());
        assert!(overridden.conditional_put(true).claims_conditional_put());
    }

    #[test]
    fn compare_and_swap_is_claimed_apart_from_conditional_put() {
        assert!(CloudOptions::new().claims_compare_and_swap());
        let off = CloudOptions::new().compare_and_swap(false);
        assert!(!off.claims_compare_and_swap() && off.claims_conditional_put());
        let create_only = CloudOptions::new()
            .endpoint("http://127.0.0.1:9000")
            .conditional_put(true);
        assert!(!create_only.claims_compare_and_swap());
        assert!(create_only.compare_and_swap(true).claims_compare_and_swap());
    }

    #[test]
    fn debug_shows_no_secret() {
        let options = CloudOptions::new()
            .endpoint("https://user:FAKE-PW@s3.example/base?X-Amz-Signature=FAKE-SIG#FAKE-FRAG")
            .credentials(
                Credentials::aws_keys("FAKE-AKID", "FAKE-SECRET").aws_session_token("FAKE-TOKEN"),
            )
            .proxy(Proxy::url("http://u:FAKE-PROXY-PW@proxy:3128"))
            .environment(Environment::empty().with_var("AWS_SECRET_ACCESS_KEY", "FAKE-ENV-SECRET"));
        let shown = format!("{options:?} {options:#?}");
        assert!(!shown.contains("FAKE"), "{shown}");
        for expected in [
            "https://<redacted>@s3.example/base<redacted>",
            "AWS access key with a session token",
            "AWS_SECRET_ACCESS_KEY",
            "http://<redacted>@proxy:3128",
        ] {
            assert!(shown.contains(expected), "{expected}: {shown}");
        }
        // An endpoint path that holds a configured secret is scrubbed.
        let options = CloudOptions::new()
            .endpoint("https://s3.example/FAKE-SECRET-IN-PATH")
            .credentials(Credentials::azure_access_key("FAKE-SECRET-IN-PATH"));
        let shown = format!("{options:?}");
        assert!(
            !shown.contains("FAKE") && shown.contains("https://s3.example/<redacted>"),
            "{shown}"
        );
    }

    #[test]
    fn debug_names_the_settings() {
        let shown = format!("{:?}", CloudOptions::new().region("eu-west-1"));
        assert!(
            shown.contains("eu-west-1") && shown.contains("CloudOptions"),
            "{shown}"
        );
    }
}
