//! TLS for the server's connections (SPEC §12.3; ROADMAP 13.0.11; ADR-0080).
//!
//! rustls on the ring provider, versions 1.2 and 1.3, offering `h2` and `http/1.1`. A [`Tls`] is what each
//! handshake reads; the handshake itself is the listener's (`incoming`), one task a connection. The files are read
//! once, at the start ([`Tls::from_files`]): a reload is ROADMAP 13.0.51.
//!
//! Nothing here prints what a file holds. A failure names the flag, the path and a reason of this module's own or of
//! rustls; the PEM parser's own errors can quote a line of the file, so they are never shown.

use std::fmt;
use std::path::Path;
use std::sync::Arc;

use rustls::pki_types::pem::{self, PemObject as _};
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use tokio_rustls::TlsAcceptor;

/// The protocols the server offers in a handshake (ALPN), the one it prefers first (SPEC §12.3): HTTP/2 for the
/// calls, and HTTP/1.1 for a health check by a client that speaks nothing else.
const ALPN: [&[u8]; 2] = [b"h2", b"http/1.1"];

/// Installs the ring provider as the process's default (SPEC §12.3), unless one is installed already. The server
/// names the provider wherever it builds a configuration, so the default is for code that does not.
///
/// rustls 0.23.48 deprecated the ring provider for its lack of post-quantum key exchange; ADR-0078 takes ring anyway
/// (aws-lc, rustls's default, needs cmake), and ADR-0080 states the cost.
#[allow(deprecated)]
pub fn install_provider() {
    if rustls::crypto::CryptoProvider::get_default().is_none()
        && rustls::crypto::ring::default_provider()
            .install_default()
            .is_err()
    {
        // Another thread installed one between the check and the install: that one stays.
    }
}

/// The ring provider, named: a configuration built with it does not depend on the process's default.
#[allow(deprecated)]
fn provider() -> Arc<rustls::crypto::CryptoProvider> {
    Arc::new(rustls::crypto::ring::default_provider())
}

/// Why a [`Tls`] could not be made. The text names no byte of a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TlsError {
    /// The certificate chain: why it was refused.
    Certificate(String),
    /// The private key: why it was refused.
    Key(String),
    /// The two together: the key is not the certificate's, or the library refuses the pair.
    Pair(String),
}

impl fmt::Display for TlsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Certificate(why) => write!(f, "the certificate chain {why}"),
            Self::Key(why) => write!(f, "the private key {why}"),
            Self::Pair(why) => write!(f, "the certificate and its private key: {why}"),
        }
    }
}

impl std::error::Error for TlsError {}

/// What a failed PEM read says, without the parser's own text, which can quote a line of the file.
fn pem_reason(err: &pem::Error) -> &'static str {
    match err {
        pem::Error::MissingSectionEnd { .. } => "has a PEM section with no end line",
        pem::Error::IllegalSectionStart { .. } => "has a PEM section whose first line is malformed",
        pem::Error::Base64Decode(_) => "has a PEM section that is not base64",
        pem::Error::Io(_) => "could not be read",
        pem::Error::NoItemsFound => "has no PEM section of the kind expected",
        // The parser's enum is `#[non_exhaustive]`.
        _ => "is not a PEM file the server reads",
    }
}

/// The certificates of a PEM file, in the file's order: at least one.
fn certificates(pem: &[u8]) -> Result<Vec<CertificateDer<'static>>, String> {
    let certs = CertificateDer::pem_slice_iter(pem)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|err| pem_reason(&err).to_owned())?;
    if certs.is_empty() {
        return Err("holds no certificate".to_owned());
    }
    Ok(certs)
}

/// The first private key of a PEM file: PKCS#8, PKCS#1 or SEC1, not encrypted.
fn private_key(pem: &[u8]) -> Result<PrivateKeyDer<'static>, String> {
    PrivateKeyDer::from_pem_slice(pem).map_err(|err| match err {
        pem::Error::NoItemsFound => {
            "holds no private key (PKCS#8, PKCS#1 or SEC1, not encrypted)".to_owned()
        }
        other => pem_reason(&other).to_owned(),
    })
}

/// The server's TLS configuration (SPEC §12.3): its certificate chain and private key, TLS 1.2 and 1.3, and the
/// protocols it offers. Cheap to clone: every clone is the same configuration.
#[derive(Clone)]
pub struct Tls {
    acceptor: TlsAcceptor,
}

impl fmt::Debug for Tls {
    /// Nothing of the configuration: it holds the private key.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Tls").finish_non_exhaustive()
    }
}

impl Tls {
    /// The configuration for a certificate chain and its private key, each the bytes of a PEM file: the server's
    /// certificate first, then the rest of its chain; and the first private key of the second file.
    ///
    /// # Errors
    /// A file that is not PEM or holds none of what it should, and a key that is not the certificate's.
    pub fn from_pem(cert: &[u8], key: &[u8]) -> Result<Self, TlsError> {
        let chain = certificates(cert).map_err(TlsError::Certificate)?;
        let key = private_key(key).map_err(TlsError::Key)?;
        let mut config = rustls::ServerConfig::builder_with_provider(provider())
            .with_safe_default_protocol_versions()
            .map_err(|err| TlsError::Pair(err.to_string()))?
            .with_no_client_auth()
            .with_single_cert(chain, key)
            .map_err(|err| TlsError::Pair(err.to_string()))?;
        config.alpn_protocols = ALPN.iter().map(|name| name.to_vec()).collect();
        Ok(Self {
            acceptor: TlsAcceptor::from(Arc::new(config)),
        })
    }

    /// [`Tls::from_pem`] of the files `--tls-cert` and `--tls-key` name (SPEC §14).
    ///
    /// # Errors
    /// A file that cannot be read, and [`Tls::from_pem`]'s. The message names the flag and the path, never what
    /// the file holds.
    pub fn from_files(cert: &Path, key: &Path) -> anyhow::Result<Self> {
        let cert_pem = read("--tls-cert", cert)?;
        let key_pem = read("--tls-key", key)?;
        Self::from_pem(&cert_pem, &key_pem).map_err(|err| match &err {
            TlsError::Certificate(_) => anyhow::anyhow!("--tls-cert {}: {err}", cert.display()),
            TlsError::Key(_) => anyhow::anyhow!("--tls-key {}: {err}", key.display()),
            TlsError::Pair(_) => anyhow::anyhow!(
                "--tls-cert {} and --tls-key {}: {err}",
                cert.display(),
                key.display()
            ),
        })
    }

    /// What makes a connection's handshake.
    pub(crate) fn acceptor(&self) -> &TlsAcceptor {
        &self.acceptor
    }
}

/// The bytes of the file a flag names. The failure is the operating system's, with the flag and the path.
pub(crate) fn read(flag: &str, path: &Path) -> anyhow::Result<Vec<u8>> {
    std::fs::read(path).map_err(|err| anyhow::anyhow!("{flag} {}: {err}", path.display()))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)] // Tests: inputs are fixed.

    use super::*;

    /// TEST certificates (`tests/fixtures/tls`): public, never a real credential.
    const SERVER_CERT: &[u8] = include_bytes!("../tests/fixtures/tls/test-server.pem");
    const SERVER_KEY: &[u8] = include_bytes!("../tests/fixtures/tls/test-server.key");
    const CLIENT_KEY: &[u8] = include_bytes!("../tests/fixtures/tls/test-client.key");
    const CA_CERT: &[u8] = include_bytes!("../tests/fixtures/tls/test-ca.pem");

    #[test]
    fn a_certificate_and_its_key_make_a_configuration_that_offers_h2_and_http1() {
        let tls = Tls::from_pem(SERVER_CERT, SERVER_KEY).unwrap();
        let offered = &tls.acceptor().config().alpn_protocols;
        assert_eq!(offered, &[b"h2".to_vec(), b"http/1.1".to_vec()]);
        // A chain: the server's certificate and its CA's after it.
        let chain = [SERVER_CERT, CA_CERT].concat();
        Tls::from_pem(&chain, SERVER_KEY).unwrap();
    }

    #[test]
    fn the_debug_output_holds_nothing_of_the_key() {
        let tls = Tls::from_pem(SERVER_CERT, SERVER_KEY).unwrap();
        assert_eq!(format!("{tls:?}"), "Tls { .. }");
    }

    /// SPEC §12.3: a file that breaks its rule is refused with a reason that quotes nothing of it.
    #[test]
    fn what_is_not_a_certificate_and_its_key_is_refused_without_quoting_the_file() {
        let secret = "MARKER-must-not-be-printed";
        let broken_start = format!("-----BEGIN {secret}\nAAAA\n-----END PRIVATE KEY-----\n");
        let not_base64 =
            format!("-----BEGIN PRIVATE KEY-----\n{secret}!!\n-----END PRIVATE KEY-----\n");
        let no_end = format!("-----BEGIN PRIVATE KEY-----\n{secret}\n");
        let encrypted =
            "-----BEGIN ENCRYPTED PRIVATE KEY-----\nAAAA\n-----END ENCRYPTED PRIVATE KEY-----\n";
        for (cert, key, expected) in [
            // Empty files, and files of the other kind.
            (
                &b""[..],
                SERVER_KEY,
                "the certificate chain holds no certificate",
            ),
            (
                SERVER_KEY,
                SERVER_KEY,
                "the certificate chain holds no certificate",
            ),
            (
                SERVER_CERT,
                &b""[..],
                "the private key holds no private key (PKCS#8, PKCS#1 or SEC1, not encrypted)",
            ),
            (
                SERVER_CERT,
                SERVER_CERT,
                "the private key holds no private key (PKCS#8, PKCS#1 or SEC1, not encrypted)",
            ),
            (
                SERVER_CERT,
                encrypted.as_bytes(),
                "the private key holds no private key (PKCS#8, PKCS#1 or SEC1, not encrypted)",
            ),
            (
                SERVER_CERT,
                not_base64.as_bytes(),
                "the private key has a PEM section that is not base64",
            ),
            (
                SERVER_CERT,
                no_end.as_bytes(),
                "the private key has a PEM section with no end line",
            ),
        ] {
            let err = Tls::from_pem(cert, key).unwrap_err().to_string();
            assert_eq!(err, expected);
        }
        // A first line that is malformed: whatever the parser makes of it, nothing of the line is printed.
        let err = Tls::from_pem(SERVER_CERT, broken_start.as_bytes())
            .unwrap_err()
            .to_string();
        assert!(err.starts_with("the private key "), "{err}");
        assert!(!err.contains("MARKER"), "{err}");
    }

    #[test]
    fn a_key_that_is_not_the_certificates_is_refused() {
        let err = Tls::from_pem(SERVER_CERT, CLIENT_KEY).unwrap_err();
        assert!(matches!(err, TlsError::Pair(_)), "{err}");
    }

    #[test]
    fn a_file_that_cannot_be_read_names_its_flag_and_path() {
        let dir = tempfile::tempdir().unwrap();
        let (cert, key) = (dir.path().join("cert.pem"), dir.path().join("key.pem"));
        let missing = Tls::from_files(&cert, &key).unwrap_err().to_string();
        assert!(
            missing.starts_with(&format!("--tls-cert {}: ", cert.display())),
            "{missing}"
        );
        std::fs::write(&cert, SERVER_CERT).unwrap();
        let missing = Tls::from_files(&cert, &key).unwrap_err().to_string();
        assert!(
            missing.starts_with(&format!("--tls-key {}: ", key.display())),
            "{missing}"
        );
        // The private key file holds a certificate: the message names the flag, the path and the reason.
        std::fs::write(&key, SERVER_CERT).unwrap();
        let wrong = Tls::from_files(&cert, &key).unwrap_err().to_string();
        assert_eq!(
            wrong,
            format!(
                "--tls-key {}: the private key holds no private key (PKCS#8, PKCS#1 or SEC1, not encrypted)",
                key.display()
            )
        );
        std::fs::write(&key, CLIENT_KEY).unwrap();
        let pair = Tls::from_files(&cert, &key).unwrap_err().to_string();
        assert!(
            pair.starts_with(&format!(
                "--tls-cert {} and --tls-key {}: ",
                cert.display(),
                key.display()
            )),
            "{pair}"
        );
        std::fs::write(&key, SERVER_KEY).unwrap();
        Tls::from_files(&cert, &key).unwrap();
    }
}
