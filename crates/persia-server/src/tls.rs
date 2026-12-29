//! TLS for the server's connections (SPEC §12.3; ROADMAP 13.0.11; ADR-0080).
//!
//! rustls on the ring provider, versions 1.2 and 1.3, offering `h2` and `http/1.1`. A [`Tls`] is what each
//! handshake reads; the handshake itself is the listener's (`incoming`), one task a connection. The files are read
//! once, at the start ([`Tls::from_files`]): a reload is ROADMAP 13.0.51.
//!
//! With a client CA ([`Tls::with_client_ca`]) the handshake asks the peer for a certificate and verifies the one it
//! presents; it lets a peer with none through, for the health checks, and the service refuses that peer's calls.
//!
//! Nothing here prints what a file holds. A failure names the flag, the path and a reason of this module's own or of
//! rustls; the PEM parser's own errors can quote a line of the file, so they are never shown.

use std::fmt;
use std::io::Read as _;
use std::path::Path;
use std::sync::Arc;

use rustls::pki_types::pem::{self, PemObject as _};
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use rustls::server::danger::ClientCertVerifier;
use rustls::server::{NoServerSessionStorage, WebPkiClientVerifier};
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

/// The longest certificate, private key or client CA file the server reads, in bytes (SPEC §12.3): 1 MiB.
pub const MAX_PEM_FILE_BYTES: usize = 1 << 20;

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
    /// The CA certificates of the clients: why the file was refused.
    ClientCa(String),
}

impl fmt::Display for TlsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Certificate(why) => write!(f, "the certificate chain {why}"),
            Self::Key(why) => write!(f, "the private key {why}"),
            Self::Pair(why) => write!(f, "the certificate and its private key: {why}"),
            Self::ClientCa(why) => write!(f, "the client CA file {why}"),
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

/// What verifies a client's certificate (SPEC §12.3 "Client certificates"): it chains to one of the certificates of
/// `pem`, each a trust anchor, and is valid now. A peer that presents none is let through the handshake, so a probe
/// reads the health checks; the service refuses that peer's calls.
fn client_verifier(pem: &[u8]) -> Result<Arc<dyn ClientCertVerifier>, TlsError> {
    let mut roots = rustls::RootCertStore::empty();
    for ca in certificates(pem).map_err(TlsError::ClientCa)? {
        // The library's reason names what it could not parse, never the bytes.
        roots.add(ca).map_err(|err| {
            TlsError::ClientCa(format!("holds a certificate the library refuses: {err}"))
        })?;
    }
    WebPkiClientVerifier::builder_with_provider(Arc::new(roots), provider())
        .allow_unauthenticated()
        .build()
        .map_err(|err| TlsError::ClientCa(format!("makes no verifier: {err}")))
}

/// The server's TLS configuration (SPEC §12.3): its certificate chain and private key, TLS 1.2 and 1.3, the
/// protocols it offers, and the CAs of its clients when it asks for client certificates. Cheap to clone: every
/// clone is the same configuration.
#[derive(Clone)]
pub struct Tls {
    acceptor: TlsAcceptor,
    /// Whether the handshake asks the peer for a certificate.
    asks_client_certificate: bool,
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
        Self::build(cert, key, None)
    }

    /// [`Tls::from_pem`], with client certificates (SPEC §12.3 "Client certificates"): `client_ca` is the bytes of a
    /// PEM file of one or more CA certificates. The handshake asks the peer for a certificate and does not require
    /// one. A certificate that does not chain to one of those CAs, or is not valid now, fails the handshake; a peer
    /// that presents none finishes it, and the service refuses its calls. Every certificate of the file is a trust
    /// anchor, whatever its extensions say. No session is resumed, so every connection's certificate is verified
    /// at its own handshake.
    ///
    /// # Errors
    /// [`Tls::from_pem`]'s, and a CA file that is not PEM, holds no certificate, or holds one the library refuses.
    pub fn with_client_ca(cert: &[u8], key: &[u8], client_ca: &[u8]) -> Result<Self, TlsError> {
        Self::build(cert, key, Some(client_ca))
    }

    fn build(cert: &[u8], key: &[u8], client_ca: Option<&[u8]>) -> Result<Self, TlsError> {
        let chain = certificates(cert).map_err(TlsError::Certificate)?;
        let key = private_key(key).map_err(TlsError::Key)?;
        let builder = rustls::ServerConfig::builder_with_provider(provider())
            .with_safe_default_protocol_versions()
            .map_err(|err| TlsError::Pair(err.to_string()))?;
        let builder = match client_ca {
            Some(pem) => builder.with_client_cert_verifier(client_verifier(pem)?),
            None => builder.with_no_client_auth(),
        };
        let mut config = builder
            .with_single_cert(chain, key)
            .map_err(|err| TlsError::Pair(err.to_string()))?;
        config.alpn_protocols = ALPN.iter().map(|name| name.to_vec()).collect();
        if client_ca.is_some() {
            // A resumed session carries the certificate its first handshake verified, and is not verified again:
            // a certificate that expired since would still authenticate. So nothing is resumed (SPEC §12.3).
            config.session_storage = Arc::new(NoServerSessionStorage {});
            config.send_tls13_tickets = 0;
        }
        Ok(Self {
            acceptor: TlsAcceptor::from(Arc::new(config)),
            asks_client_certificate: client_ca.is_some(),
        })
    }

    /// The configuration of the files `--tls-cert`, `--tls-key` and, when given, `--tls-client-ca` name (SPEC
    /// §14): [`Tls::from_pem`], or [`Tls::with_client_ca`].
    ///
    /// # Errors
    /// A file that cannot be read, and [`Tls::with_client_ca`]'s. The message names the flag and the path, never
    /// what the file holds.
    pub fn from_files(cert: &Path, key: &Path, client_ca: Option<&Path>) -> anyhow::Result<Self> {
        let cert_pem = read("--tls-cert", cert)?;
        let key_pem = read("--tls-key", key)?;
        let ca_pem = match client_ca {
            Some(path) => Some(read("--tls-client-ca", path)?),
            None => None,
        };
        Self::build(&cert_pem, &key_pem, ca_pem.as_deref()).map_err(|err| match (&err, client_ca) {
            (TlsError::Certificate(_), _) => {
                anyhow::anyhow!("--tls-cert {}: {err}", cert.display())
            }
            (TlsError::Key(_), _) => anyhow::anyhow!("--tls-key {}: {err}", key.display()),
            (TlsError::ClientCa(_), Some(ca)) => {
                anyhow::anyhow!("--tls-client-ca {}: {err}", ca.display())
            }
            (TlsError::Pair(_) | TlsError::ClientCa(_), _) => anyhow::anyhow!(
                "--tls-cert {} and --tls-key {}: {err}",
                cert.display(),
                key.display()
            ),
        })
    }

    /// Whether the handshake asks the peer for a certificate (`--tls-client-ca`): the service then refuses a call
    /// on a connection whose peer presented none (SPEC §12.3).
    #[must_use]
    pub const fn asks_client_certificate(&self) -> bool {
        self.asks_client_certificate
    }

    /// What makes a connection's handshake.
    pub(crate) fn acceptor(&self) -> &TlsAcceptor {
        &self.acceptor
    }
}

/// The bytes of the file a flag names, which holds at most [`MAX_PEM_FILE_BYTES`]: that many and one byte are
/// read, whatever the file is (a device that never ends), and a longer file is refused. The failure names the flag
/// and the path, with the operating system's reason or the limit.
pub(crate) fn read(flag: &str, path: &Path) -> anyhow::Result<Vec<u8>> {
    let failed = |err: &dyn fmt::Display| anyhow::anyhow!("{flag} {}: {err}", path.display());
    let file = std::fs::File::open(path).map_err(|err| failed(&err))?;
    let mut bytes = Vec::new();
    let most = u64::try_from(MAX_PEM_FILE_BYTES)
        .unwrap_or(u64::MAX)
        .saturating_add(1);
    file.take(most)
        .read_to_end(&mut bytes)
        .map_err(|err| failed(&err))?;
    if bytes.len() > MAX_PEM_FILE_BYTES {
        return Err(failed(&format_args!(
            "is longer than {MAX_PEM_FILE_BYTES} bytes"
        )));
    }
    Ok(bytes)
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
    const OTHER_CA_CERT: &[u8] = include_bytes!("../tests/fixtures/tls/test-other-ca.pem");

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

    /// SPEC §12.3: the private key is read in each of its three forms, PKCS#8 (the other tests), SEC1 and PKCS#1.
    #[test]
    fn a_private_key_in_sec1_or_pkcs1_is_read() {
        let sec1 = include_bytes!("../tests/fixtures/tls/test-server-sec1.key");
        assert!(
            sec1.windows(22)
                .any(|line| line == b"BEGIN EC PRIVATE KEY--")
        );
        Tls::from_pem(SERVER_CERT, sec1).unwrap();

        let rsa_cert = include_bytes!("../tests/fixtures/tls/test-rsa-server.pem");
        let pkcs1 = include_bytes!("../tests/fixtures/tls/test-rsa-server.key");
        assert!(
            pkcs1
                .windows(23)
                .any(|line| line == b"BEGIN RSA PRIVATE KEY--")
        );
        Tls::from_pem(rsa_cert, pkcs1).unwrap();
        // Each key is its own certificate's and not the other's.
        let err = Tls::from_pem(SERVER_CERT, pkcs1).unwrap_err();
        assert!(matches!(err, TlsError::Pair(_)), "{err}");
    }

    /// SPEC §12.3: a file of a flag is at most 1 MiB, and no more than that and one byte is read of it: a device
    /// that never ends is refused, by its flag and path, and does not grow the process.
    #[cfg(unix)]
    #[test]
    fn a_file_longer_than_the_limit_is_refused_and_not_read_to_its_end() {
        let dir = tempfile::tempdir().unwrap();
        let (cert, key) = (dir.path().join("cert.pem"), dir.path().join("key.pem"));
        std::fs::write(&cert, SERVER_CERT).unwrap();
        std::fs::write(&key, SERVER_KEY).unwrap();
        let endless = Path::new("/dev/zero");
        let reason = format!("is longer than {MAX_PEM_FILE_BYTES} bytes");
        for (flag, files) in [
            ("--tls-cert", (endless, key.as_path(), None)),
            ("--tls-key", (cert.as_path(), endless, None)),
            (
                "--tls-client-ca",
                (cert.as_path(), key.as_path(), Some(endless)),
            ),
        ] {
            let (cert, key, client_ca) = files;
            let err = Tls::from_files(cert, key, client_ca)
                .unwrap_err()
                .to_string();
            assert_eq!(err, format!("{flag} /dev/zero: {reason}"));
        }
        // A file of exactly the limit is read: it is refused for what it holds, not for its length.
        let padded = [
            SERVER_CERT,
            &vec![b'\n'; MAX_PEM_FILE_BYTES - SERVER_CERT.len()],
        ]
        .concat();
        std::fs::write(&cert, &padded).unwrap();
        Tls::from_files(&cert, &key, None).unwrap();
        std::fs::write(&cert, [&padded[..], b"\n"].concat()).unwrap();
        let err = Tls::from_files(&cert, &key, None).unwrap_err().to_string();
        assert_eq!(err, format!("--tls-cert {}: {reason}", cert.display()));
    }

    /// SPEC §12.3: the server installs the ring provider as the process's default, and a second install changes
    /// nothing.
    #[test]
    fn the_ring_provider_is_installed_as_the_process_default() {
        install_provider();
        let installed = rustls::crypto::CryptoProvider::get_default().unwrap();
        let ring = provider();
        assert_eq!(
            format!("{:?}", installed.cipher_suites),
            format!("{:?}", ring.cipher_suites)
        );
        install_provider();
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
        let missing = Tls::from_files(&cert, &key, None).unwrap_err().to_string();
        assert!(
            missing.starts_with(&format!("--tls-cert {}: ", cert.display())),
            "{missing}"
        );
        std::fs::write(&cert, SERVER_CERT).unwrap();
        let missing = Tls::from_files(&cert, &key, None).unwrap_err().to_string();
        assert!(
            missing.starts_with(&format!("--tls-key {}: ", key.display())),
            "{missing}"
        );
        // The private key file holds a certificate: the message names the flag, the path and the reason.
        std::fs::write(&key, SERVER_CERT).unwrap();
        let wrong = Tls::from_files(&cert, &key, None).unwrap_err().to_string();
        assert_eq!(
            wrong,
            format!(
                "--tls-key {}: the private key holds no private key (PKCS#8, PKCS#1 or SEC1, not encrypted)",
                key.display()
            )
        );
        std::fs::write(&key, CLIENT_KEY).unwrap();
        let pair = Tls::from_files(&cert, &key, None).unwrap_err().to_string();
        assert!(
            pair.starts_with(&format!(
                "--tls-cert {} and --tls-key {}: ",
                cert.display(),
                key.display()
            )),
            "{pair}"
        );
        std::fs::write(&key, SERVER_KEY).unwrap();
        Tls::from_files(&cert, &key, None).unwrap();
    }

    /// SPEC §12.3 "Client certificates": with a client CA the configuration asks for client certificates and
    /// resumes no session, so every connection's certificate is verified at its own handshake. Without one it asks
    /// for none, and sessions are resumed as the library has it.
    #[test]
    fn a_client_ca_makes_a_configuration_that_asks_for_certificates_and_resumes_nothing() {
        let plain = Tls::from_pem(SERVER_CERT, SERVER_KEY).unwrap();
        assert!(!plain.asks_client_certificate());
        assert!(plain.acceptor().config().session_storage.can_cache());
        assert_ne!(plain.acceptor().config().send_tls13_tickets, 0);

        let asking = Tls::with_client_ca(SERVER_CERT, SERVER_KEY, CA_CERT).unwrap();
        assert!(asking.asks_client_certificate());
        let config = asking.acceptor().config();
        assert!(!config.session_storage.can_cache());
        assert_eq!(config.send_tls13_tickets, 0);
        assert_eq!(
            config.alpn_protocols,
            [b"h2".to_vec(), b"http/1.1".to_vec()]
        );
        assert_eq!(format!("{asking:?}"), "Tls { .. }");
        // A file of two CAs.
        let two = [CA_CERT, OTHER_CA_CERT].concat();
        assert!(
            Tls::with_client_ca(SERVER_CERT, SERVER_KEY, &two)
                .unwrap()
                .asks_client_certificate()
        );
    }

    /// SPEC §12.3: a client CA file that holds no certificate, or one the library cannot read, is refused with a
    /// reason that quotes nothing of it.
    #[test]
    fn a_client_ca_file_that_is_not_one_is_refused_without_quoting_it() {
        let not_base64 = "-----BEGIN CERTIFICATE-----\nMARKER-must-not-be-printed!!\n-----END CERTIFICATE-----\n";
        for (ca, expected) in [
            (&b""[..], "the client CA file holds no certificate"),
            (SERVER_KEY, "the client CA file holds no certificate"),
            (
                not_base64.as_bytes(),
                "the client CA file has a PEM section that is not base64",
            ),
        ] {
            let err = Tls::with_client_ca(SERVER_CERT, SERVER_KEY, ca).unwrap_err();
            assert!(matches!(err, TlsError::ClientCa(_)), "{err}");
            assert_eq!(err.to_string(), expected);
        }
        // A certificate section whose bytes are no certificate: base64 of "MARKER-must-not-be-printed".
        let no_certificate = "-----BEGIN CERTIFICATE-----\nTUFSS0VSLW11c3Qtbm90LWJlLXByaW50ZWQ=\n-----END CERTIFICATE-----\n";
        let err = Tls::with_client_ca(SERVER_CERT, SERVER_KEY, no_certificate.as_bytes())
            .unwrap_err()
            .to_string();
        assert!(
            err.starts_with("the client CA file holds a certificate the library refuses: "),
            "{err}"
        );
        assert!(
            !err.contains("MARKER") && !err.contains("TUFSS0VS"),
            "{err}"
        );
        // The server's own files are still checked first.
        let err = Tls::with_client_ca(SERVER_KEY, SERVER_KEY, CA_CERT).unwrap_err();
        assert!(matches!(err, TlsError::Certificate(_)), "{err}");
    }

    /// SPEC §14: a client CA file the server cannot read or refuses is named by its flag and its path.
    #[test]
    fn a_client_ca_file_that_is_refused_names_its_flag_and_path() {
        let dir = tempfile::tempdir().unwrap();
        let (cert, key, ca) = (
            dir.path().join("cert.pem"),
            dir.path().join("key.pem"),
            dir.path().join("ca.pem"),
        );
        std::fs::write(&cert, SERVER_CERT).unwrap();
        std::fs::write(&key, SERVER_KEY).unwrap();
        let missing = Tls::from_files(&cert, &key, Some(&ca))
            .unwrap_err()
            .to_string();
        assert!(
            missing.starts_with(&format!("--tls-client-ca {}: ", ca.display())),
            "{missing}"
        );
        std::fs::write(&ca, SERVER_KEY).unwrap();
        let refused = Tls::from_files(&cert, &key, Some(&ca))
            .unwrap_err()
            .to_string();
        assert_eq!(
            refused,
            format!(
                "--tls-client-ca {}: the client CA file holds no certificate",
                ca.display()
            )
        );
        std::fs::write(&ca, CA_CERT).unwrap();
        let tls = Tls::from_files(&cert, &key, Some(&ca)).unwrap();
        assert!(tls.asks_client_certificate());
        assert!(
            !Tls::from_files(&cert, &key, None)
                .unwrap()
                .asks_client_certificate()
        );
    }
}
