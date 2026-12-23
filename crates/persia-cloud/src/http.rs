//! Persia's own HTTP client for `object_store` (ADR-0078 decision 5): reqwest with rustls on ring, HTTP/2, no retries
//! and Persia's timeouts, so the store's `RetryPolicy` is the only retry loop (SPEC §10.1.2).

use object_store::client::{HttpClient, HttpConnector};
use object_store::{ClientConfigKey, ClientOptions};

use crate::options::{CONNECT_TIMEOUT, READ_TIMEOUT};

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
        let client = reqwest::Client::builder()
            .user_agent(concat!("persia-cloud/", env!("CARGO_PKG_VERSION")))
            .retry(reqwest::retry::never())
            .connect_timeout(CONNECT_TIMEOUT)
            .read_timeout(READ_TIMEOUT)
            .https_only(!allow_http)
            .build()
            .map_err(|source| object_store::Error::Generic {
                store: "persia-cloud",
                source: Box::new(source),
            })?;
        Ok(HttpClient::new(client))
    }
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
    fn a_client_builds_with_the_ring_provider() {
        Connector.connect(&ClientOptions::new()).unwrap();
        assert!(rustls::crypto::CryptoProvider::get_default().is_some());
        // Twice: the provider is installed once.
        Connector
            .connect(&ClientOptions::new().with_allow_http(true))
            .unwrap();
    }
}
