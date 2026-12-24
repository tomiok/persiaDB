//! Persia's own HTTP client for `object_store` (ADR-0078 decision 5 and its amendment): reqwest with rustls on ring,
//! HTTP/2, no retries, no redirects, and Persia's timeouts through its own [`IdleService`], so the store's `RetryPolicy`
//! is the only retry loop (SPEC §10.1.2).

use object_store::client::{HttpClient, HttpConnector};
use std::time::Duration;

use object_store::{ClientConfigKey, ClientOptions};

use crate::options::{CloudOptions, POOL_IDLE_TIMEOUT};
use crate::service::IdleService;

/// Builds the client every request of a store goes through: the store's own, and the credential clients of the
/// provider's library.
#[derive(Debug, Clone)]
pub(crate) struct Connector {
    connect: Duration,
    idle: Duration,
    tcp_user_timeout: bool,
}

impl Connector {
    pub(crate) fn new(options: &CloudOptions) -> Self {
        Self {
            connect: options.connect_timeout,
            idle: options.idle_timeout,
            tcp_user_timeout: options.tcp_user_timeout,
        }
    }
}

/// The connect timeout of a client: the store's `connect` option, or less when the library asks for less (its 1 s for
/// the instance metadata endpoints, so a machine off the cloud fails fast), and never more than the idle timeout, whose
/// clock also runs while connecting (SPEC §10.1.2).
fn connect_timeout(asked: Option<Duration>, connect: Duration, idle: Duration) -> Duration {
    asked.map_or(connect, |asked| asked.min(connect)).min(idle)
}

impl HttpConnector for Connector {
    /// `options` says whether this client may speak plain HTTP: the store's own client has the store's setting, and
    /// the library's credential client is allowed it for the instance metadata endpoint (`http://169.254.169.254`)
    /// and refused it where the credentials must not cross plain HTTP.
    fn connect(&self, options: &ClientOptions) -> object_store::Result<HttpClient> {
        install_ring_provider();
        let allow_http = options
            .get_config_value(&ClientConfigKey::AllowHttp)
            .is_some_and(|value| value == "true");
        // The store builds its options with no connect timeout, so only the library's metadata clients ask for one.
        let asked = options
            .get_config_value(&ClientConfigKey::ConnectTimeout)
            .and_then(|text| parse_duration(&text));
        let builder = reqwest::Client::builder()
            .user_agent(concat!("persia-cloud/", env!("CARGO_PKG_VERSION")))
            .retry(reqwest::retry::never())
            // A 3xx is answered as is (`Io`): following it would send the request, its signature or a SAS query
            // included, to the host the `Location` names, and `Referer` would carry the query there (SPEC §10.1.2).
            .redirect(reqwest::redirect::Policy::none())
            .referer(false)
            .connect_timeout(connect_timeout(asked, self.connect, self.idle))
            // No read timeout and no whole-request timeout: the idle timeout is the service's.
            .pool_idle_timeout(POOL_IDLE_TIMEOUT)
            .https_only(!allow_http)
            // Bytes as stored: no transparent decompression (none is compiled in; said here as object_store does).
            .no_gzip()
            .no_brotli()
            .no_zstd()
            .no_deflate();
        // Data sent and unacknowledged for the idle timeout closes the connection in the kernel too (Linux only).
        #[cfg(any(target_os = "android", target_os = "fuchsia", target_os = "linux"))]
        let builder = builder.tcp_user_timeout(self.tcp_user_timeout.then_some(self.idle));
        let client = builder
            .build()
            .map_err(|source| object_store::Error::Generic {
                store: "persia-cloud",
                source: Box::new(source),
            })?;
        Ok(HttpClient::new(IdleService::new(client, self.idle)))
    }
}

/// A duration as `object_store` writes one (`1s`, `500ms`, `1s 500ms`); `None` for anything else, which leaves Persia's.
fn parse_duration(text: &str) -> Option<Duration> {
    let mut total = Duration::ZERO;
    for part in text.split_whitespace() {
        let digits = part.find(|c: char| !c.is_ascii_digit())?;
        let (number, unit) = part.split_at(digits);
        let number: u64 = number.parse().ok()?;
        let part = match unit {
            "s" => Duration::from_secs(number),
            "ms" => Duration::from_millis(number),
            _ => return None,
        };
        total = total.checked_add(part)?;
    }
    (!text.trim().is_empty()).then_some(total)
}

/// rustls needs a crypto provider; with no default installed, reqwest would panic. The ring provider is installed as
/// the process default unless the process installed one first (then that one is used): rustls's own mechanism, and
/// the only way to give reqwest's platform verifier a provider without another dependency. Two effects on the host
/// process (SPEC §10.1.2): a later `install_default` of its own fails (it returns an error, which some code unwraps),
/// and a provider it installed first is the one the store's TLS uses.
///
/// rustls 0.23.48 deprecated the ring provider for its lack of post-quantum key exchange; ADR-0078 takes ring anyway
/// (aws-lc, rustls's default, needs cmake), and states the cost.
#[allow(deprecated)]
pub(crate) fn install_ring_provider() {
    if rustls::crypto::CryptoProvider::get_default().is_none()
        && rustls::crypto::ring::default_provider()
            .install_default()
            .is_err()
    {
        // Another thread installed one between the check and the install: that one is used.
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations_parse_as_object_store_writes_them() {
        assert_eq!(parse_duration("1s"), Some(Duration::from_secs(1)));
        assert_eq!(parse_duration("500ms"), Some(Duration::from_millis(500)));
        assert_eq!(
            parse_duration("1s 500ms"),
            Some(Duration::from_millis(1500))
        );
        for text in ["", "1", "s", "1h", "1.5s", "-1s", "99999999999999999999s"] {
            assert_eq!(parse_duration(text), None, "{text:?}");
        }
        // What the credential client is given round-trips through object_store's own formatting.
        let options = ClientOptions::new().with_connect_timeout(Duration::from_secs(1));
        let text = options
            .get_config_value(&ClientConfigKey::ConnectTimeout)
            .unwrap();
        assert_eq!(parse_duration(&text), Some(Duration::from_secs(1)));
    }

    #[test]
    fn the_connect_timeout_is_the_smallest_asked() {
        let (s, ms) = (Duration::from_secs, Duration::from_millis);
        // The store's own client asks for nothing: the option.
        assert_eq!(connect_timeout(None, s(5), s(30)), s(5));
        // The library's metadata clients ask for 1 s: they get it, or less if the option is less.
        assert_eq!(connect_timeout(Some(s(1)), s(5), s(30)), s(1));
        assert_eq!(connect_timeout(Some(s(1)), ms(300), s(30)), ms(300));
        // A larger ask never raises the option.
        assert_eq!(connect_timeout(Some(s(90)), s(5), s(30)), s(5));
        // The idle timeout's clock runs while connecting too.
        assert_eq!(connect_timeout(None, s(5), ms(200)), ms(200));
        assert_eq!(connect_timeout(Some(s(1)), s(5), ms(200)), ms(200));
    }

    #[test]
    fn the_store_options_ask_no_connect_timeout_and_the_metadata_ones_ask_1_s() {
        // object_store gives the credential clients `metadata_options()`, which set 1 s on top of the store's options;
        // with the store's disabled, every other client asks for nothing and gets the option (SPEC §10.1.2).
        let store = ClientOptions::new().with_connect_timeout_disabled();
        assert_eq!(
            store.get_config_value(&ClientConfigKey::ConnectTimeout),
            None
        );
        // A clone with 1 s, as `metadata_options` makes it.
        let metadata = store.clone().with_connect_timeout(Duration::from_secs(1));
        let asked = metadata
            .get_config_value(&ClientConfigKey::ConnectTimeout)
            .and_then(|text| parse_duration(&text));
        assert_eq!(asked, Some(Duration::from_secs(1)));
    }

    #[test]
    fn a_client_builds_with_the_ring_provider() {
        let connector = Connector::new(&CloudOptions::new());
        connector.connect(&ClientOptions::new()).unwrap();
        assert!(rustls::crypto::CryptoProvider::get_default().is_some());
        // Twice: the provider is installed once.
        connector
            .connect(&ClientOptions::new().with_allow_http(true))
            .unwrap();
    }
}
