//! Persia's own HTTP client for `object_store` (ADR-0078 decision 5): reqwest with rustls on ring, HTTP/2, no retries
//! and Persia's timeouts, so the store's `RetryPolicy` is the only retry loop (SPEC §10.1.2).

use object_store::client::{HttpClient, HttpConnector};
use std::time::Duration;

use object_store::{ClientConfigKey, ClientOptions};

use crate::options::{CONNECT_TIMEOUT, POOL_IDLE_TIMEOUT, READ_TIMEOUT};

/// Builds the `reqwest::Client` every request of a store goes through.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Connector;

impl HttpConnector for Connector {
    /// `options` says whether this client may speak plain HTTP: the store's own client has the store's setting, and
    /// the library's credential client is allowed it for the instance metadata endpoint (`http://169.254.169.254`)
    /// and refused it where the credentials must not cross plain HTTP.
    fn connect(&self, options: &ClientOptions) -> object_store::Result<HttpClient> {
        install_ring_provider();
        let allow_http = options
            .get_config_value(&ClientConfigKey::AllowHttp)
            .is_some_and(|value| value == "true");
        // The credential client asks for 1 s to reach the instance metadata endpoint, so a machine off the cloud
        // fails fast; Persia's 5 s stays the ceiling.
        let connect_timeout = options
            .get_config_value(&ClientConfigKey::ConnectTimeout)
            .and_then(|text| parse_duration(&text))
            .map_or(CONNECT_TIMEOUT, |asked| asked.min(CONNECT_TIMEOUT));
        let client = reqwest::Client::builder()
            .user_agent(concat!("persia-cloud/", env!("CARGO_PKG_VERSION")))
            .retry(reqwest::retry::never())
            // A 3xx is answered as is (`Io`): following it would send the request, its signature or a SAS query
            // included, to the host the `Location` names, and `Referer` would carry the query there (SPEC §10.1.2).
            .redirect(reqwest::redirect::Policy::none())
            .referer(false)
            .connect_timeout(connect_timeout)
            .read_timeout(READ_TIMEOUT)
            .pool_idle_timeout(POOL_IDLE_TIMEOUT)
            .https_only(!allow_http)
            // Bytes as stored: no transparent decompression (none is compiled in; said here as object_store does).
            .no_gzip()
            .no_brotli()
            .no_zstd()
            .no_deflate()
            .build()
            .map_err(|source| object_store::Error::Generic {
                store: "persia-cloud",
                source: Box::new(source),
            })?;
        Ok(HttpClient::new(client))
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
fn install_ring_provider() {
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
    fn a_client_builds_with_the_ring_provider() {
        Connector.connect(&ClientOptions::new()).unwrap();
        assert!(rustls::crypto::CryptoProvider::get_default().is_some());
        // Twice: the provider is installed once.
        Connector
            .connect(&ClientOptions::new().with_allow_http(true))
            .unwrap();
    }
}
