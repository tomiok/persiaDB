//! What a [`CloudStorage`](crate::CloudStorage) is opened with, beside its URL (SPEC §10.1.2, §10.3).

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use persia_storage::retry::{Clock, Jitter, RetryPolicy, SystemClock};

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
/// Credentials come from each provider's chain and explicit overrides in ROADMAP 12.1.3. Until then a store signs with
/// what the provider's library finds without being told (SPEC §10.1.2): on S3 and Azure, the instance metadata
/// credentials (an EC2 instance, an Azure VM's managed identity, with `IDENTITY_HEADER` when set); on GCS with signing
/// on, the gcloud application default credentials file under `$HOME` (`%APPDATA%` on Windows) if there is one, else the instance metadata (a GCE instance, its host
/// taken from `GCE_METADATA_HOST`, `GCE_METADATA_ROOT` or `GCE_METADATA_IP` when set). No other credential variable is
/// read, so ECS and EKS task roles, keys in the environment and workload identity wait for 12.1.3. Requests go through
/// the proxy `HTTPS_PROXY`, `HTTP_PROXY` or `ALL_PROXY` names, unless `NO_PROXY` excludes the host.
///
/// ```
/// use persia_cloud::CloudOptions;
///
/// let options = CloudOptions::new()
///     .endpoint("http://127.0.0.1:9000") // `MinIO`
///     .allow_http(true)
///     .conditional_put(true); // this endpoint honours If-None-Match
/// # drop(options);
/// ```
#[derive(Clone)]
pub struct CloudOptions {
    pub(crate) endpoint: Option<String>,
    pub(crate) region: Option<String>,
    pub(crate) allow_http: bool,
    pub(crate) conditional_put: Option<bool>,
    pub(crate) skip_signature: bool,
    pub(crate) retry: RetryPolicy,
    pub(crate) request_budget: Option<Duration>,
    pub(crate) connect_timeout: Duration,
    pub(crate) idle_timeout: Duration,
    pub(crate) tcp_user_timeout: bool,
    pub(crate) clock: Arc<dyn Clock>,
    pub(crate) jitter: Arc<Jitter>,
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
            skip_signature: false,
            retry: RetryPolicy::default(),
            request_budget: None,
            connect_timeout: DEFAULT_CONNECT_TIMEOUT,
            idle_timeout: DEFAULT_IDLE_TIMEOUT,
            tcp_user_timeout: true,
            clock: Arc::new(SystemClock),
            jitter: Arc::new(Jitter::from_entropy()),
        }
    }

    /// Sends requests to `endpoint` instead of the provider's (`MinIO`, a gateway, an emulator: SPEC §10.3). An
    /// overridden endpoint claims no `conditional_put` unless [`conditional_put`](Self::conditional_put) says so.
    #[must_use]
    pub fn endpoint(mut self, endpoint: impl Into<String>) -> Self {
        self.endpoint = Some(endpoint.into());
        self
    }

    /// The region (S3). Without it, S3 uses `us-east-1`.
    #[must_use]
    pub fn region(mut self, region: impl Into<String>) -> Self {
        self.region = Some(region.into());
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

    /// The retry policy for `Transient` failures (SPEC §10.1). The store makes no other retry.
    #[must_use]
    pub fn retry(mut self, policy: RetryPolicy) -> Self {
        self.retry = policy;
        self
    }

    /// The request budget (SPEC §10.1): no retry of a call starts after `budget` has passed since the call began, on the
    /// clock's monotonic time. The first attempt always runs and an attempt in progress is never cut, so a call can last
    /// its budget plus one attempt. Unlimited unless set: the retry policy's `max_attempts` is then the bound.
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

    /// Unsigned requests, for this crate's tests against a scripted server. Credentials are ROADMAP 12.1.3.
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
}

impl fmt::Debug for CloudOptions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CloudOptions")
            .field("endpoint", &self.endpoint)
            .field("region", &self.region)
            .field("allow_http", &self.allow_http)
            .field("conditional_put", &self.conditional_put)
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
    fn debug_names_the_settings() {
        let shown = format!("{:?}", CloudOptions::new().region("eu-west-1"));
        assert!(
            shown.contains("eu-west-1") && shown.contains("CloudOptions"),
            "{shown}"
        );
    }
}
