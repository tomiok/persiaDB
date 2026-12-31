//! TLS for the tests (SPEC §12.3; ROADMAP 13.0.11): the TEST certificates of `tests/fixtures/tls`, a generated
//! client that trusts the TEST CA, and a peer that makes a handshake by itself, to offer what a client library
//! would not.
//!
//! Every certificate and key here is a TEST one: public, in the repository, and a credential of nothing.

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;

use rustls::pki_types::pem::PemObject as _;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, ServerName};
use tokio::io::{AsyncRead, AsyncReadExt as _, AsyncWrite, AsyncWriteExt as _};
use tokio::net::TcpStream;
use tonic::transport::{Certificate, Channel, ClientTlsConfig, Endpoint, Identity};

use super::{Client, Runtime};

/// The TEST CA that signed the TEST server's and the TEST client's certificates.
pub const CA: &str = "test-ca.pem";
/// The TEST server's certificate and private key: `localhost`, `127.0.0.1` and `::1`.
pub const SERVER: (&str, &str) = ("test-server.pem", "test-server.key");
/// A TEST client's certificate and private key, of the TEST CA.
pub const CLIENT: (&str, &str) = ("test-client.pem", "test-client.key");
/// Another TEST CA, which the TEST server's `--tls-client-ca` does not name, and a TEST client of it.
pub const OTHER_CA: &str = "test-other-ca.pem";
pub const OTHER_CLIENT: (&str, &str) = ("test-other-client.pem", "test-other-client.key");
/// A TEST client certificate of the TEST CA that was valid on one day of 2020 only, and its key.
pub const EXPIRED_CLIENT: (&str, &str) = ("test-expired-client.pem", "test-expired-client.key");
/// A TEST client certificate of the TEST CA that will be valid on one day of 2120 only, and its key.
pub const FUTURE_CLIENT: (&str, &str) = ("test-future-client.pem", "test-future-client.key");
/// A TEST self-signed certificate that says it is no CA (`CA:FALSE`), and a TEST client certificate it signed.
pub const PLAIN_ANCHOR: &str = "test-plain-anchor.pem";
pub const PLAIN_CLIENT: (&str, &str) = ("test-plain-client.pem", "test-plain-client.key");

/// The path of a TEST certificate or key.
pub fn fixture_path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/tls")
        .join(name)
}

/// The bytes of a TEST certificate or key.
pub fn fixture(name: &str) -> Vec<u8> {
    let path = fixture_path(name);
    std::fs::read(&path).unwrap_or_else(|err| panic!("{}: {err}", path.display()))
}

/// The TLS of a test server: the TEST server's certificate and key.
pub fn server_tls() -> persia_server::Tls {
    persia_server::Tls::from_pem(&fixture(SERVER.0), &fixture(SERVER.1)).unwrap()
}

/// The TEST server's TLS configuration that asks for client certificates of the TEST CA (SPEC §12.3).
pub fn server_mtls() -> persia_server::Tls {
    persia_server::Tls::with_client_ca(&fixture(SERVER.0), &fixture(SERVER.1), &fixture(CA))
        .unwrap()
}

/// Where a client over TLS connects to the server at `addr`: one that trusts the TEST CA and presents `identity`,
/// a certificate and its key, when it has one. For a client that connects on a runtime of its own; [`channel`]
/// connects on a [`Runtime`].
pub fn endpoint(
    addr: SocketAddr,
    identity: Option<(&str, &str)>,
) -> Result<Endpoint, tonic::transport::Error> {
    let mut tls = ClientTlsConfig::new().ca_certificate(Certificate::from_pem(fixture(CA)));
    if let Some((cert, key)) = identity {
        tls = tls.identity(Identity::from_pem(fixture(cert), fixture(key)));
    }
    Endpoint::from_shared(format!("https://{addr}"))
        .unwrap()
        .tls_config(tls)
}

/// A channel over TLS to the server at `addr`, from a client that trusts the TEST CA and presents `identity`, a
/// certificate and its key, when it has one. An error is a handshake the server or the client refused.
pub fn channel(
    runtime: &Runtime,
    addr: SocketAddr,
    identity: Option<(&str, &str)>,
) -> Result<Channel, tonic::transport::Error> {
    runtime.block_on(endpoint(addr, identity)?.connect())
}

/// A generated client over TLS that trusts the TEST CA and presents no certificate.
#[track_caller]
pub fn client(runtime: &Runtime, addr: SocketAddr) -> Client {
    Client::new(channel(runtime, addr, None).unwrap())
}

/// A peer that makes its own handshake: what it offers (ALPN), which versions it speaks, and the certificate it
/// presents. The default offers no protocol, speaks TLS 1.2 and 1.3, and presents nothing. It trusts the TEST CA.
#[derive(Debug, Clone, Default)]
pub struct Peer {
    pub alpn: Vec<&'static str>,
    /// The one version the peer speaks, or both.
    pub only: Option<&'static rustls::SupportedProtocolVersion>,
    /// A certificate and its key, by the names of their TEST files.
    pub identity: Option<(&'static str, &'static str)>,
}

impl Peer {
    #[allow(deprecated)] // The ring provider, as the server (ADR-0078).
    fn config(&self) -> Arc<rustls::ClientConfig> {
        let mut roots = rustls::RootCertStore::empty();
        for cert in CertificateDer::pem_slice_iter(&fixture(CA)) {
            roots.add(cert.unwrap()).unwrap();
        }
        let versions: &[&rustls::SupportedProtocolVersion] = match &self.only {
            Some(version) => std::slice::from_ref(version),
            None => rustls::ALL_VERSIONS,
        };
        let builder = rustls::ClientConfig::builder_with_provider(Arc::new(
            rustls::crypto::ring::default_provider(),
        ))
        .with_protocol_versions(versions)
        .unwrap()
        .with_root_certificates(roots);
        let mut config = match self.identity {
            Some((cert, key)) => {
                let chain = CertificateDer::pem_slice_iter(&fixture(cert))
                    .collect::<Result<Vec<_>, _>>()
                    .unwrap();
                let key = PrivateKeyDer::from_pem_slice(&fixture(key)).unwrap();
                builder.with_client_auth_cert(chain, key).unwrap()
            }
            None => builder.with_no_client_auth(),
        };
        config.alpn_protocols = self
            .alpn
            .iter()
            .map(|name| name.as_bytes().to_vec())
            .collect();
        Arc::new(config)
    }

    fn name() -> ServerName<'static> {
        ServerName::try_from("localhost").unwrap()
    }

    /// The peer's connection to `addr` after its handshake, or the handshake's failure.
    pub async fn connect(
        &self,
        addr: SocketAddr,
    ) -> std::io::Result<tokio_rustls::client::TlsStream<TcpStream>> {
        Self::connect_by(&self.connector(), addr).await
    }

    /// What makes this peer's handshakes. Connections made by one connector share its session store, so a later
    /// one resumes an earlier one's session where the server lets it.
    pub fn connector(&self) -> tokio_rustls::TlsConnector {
        tokio_rustls::TlsConnector::from(self.config())
    }

    /// A connection to `addr` after its handshake by `connector`, or the handshake's failure.
    pub async fn connect_by(
        connector: &tokio_rustls::TlsConnector,
        addr: SocketAddr,
    ) -> std::io::Result<tokio_rustls::client::TlsStream<TcpStream>> {
        let stream = TcpStream::connect(addr).await?;
        connector.connect(Self::name(), stream).await
    }

    /// A blocking stream over `socket`, which makes its handshake at the first write or read.
    pub fn blocking(
        &self,
        socket: std::net::TcpStream,
    ) -> rustls::StreamOwned<rustls::ClientConnection, std::net::TcpStream> {
        let conn = rustls::ClientConnection::new(self.config(), Self::name()).unwrap();
        rustls::StreamOwned::new(conn, socket)
    }

    /// The first bytes the peer sends in a handshake: its `ClientHello`.
    pub fn hello(&self) -> Vec<u8> {
        let mut conn = rustls::ClientConnection::new(self.config(), Self::name()).unwrap();
        let mut hello = Vec::new();
        while conn.wants_write() {
            conn.write_tls(&mut hello).unwrap();
        }
        hello
    }
}

/// The status of a `GET` of `path` over HTTP/1.1 on `stream`, which stays open: the answer's head is read to its
/// end, and an answer of the server's own (a health check, a refusal) has no body.
pub async fn get<S: AsyncRead + AsyncWrite + Unpin>(stream: &mut S, path: &str) -> u16 {
    let request = format!("GET {path} HTTP/1.1\r\nhost: persia\r\n\r\n");
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut head = Vec::new();
    let mut byte = [0_u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        let read = stream.read(&mut byte).await.unwrap();
        let so_far = String::from_utf8_lossy(&head);
        assert_ne!(read, 0, "the connection ended inside an answer: {so_far:?}");
        head.push(byte[0]);
    }
    let head = String::from_utf8(head).unwrap();
    assert!(!head.contains("grpc-status"), "{head}");
    let status = head.strip_prefix("HTTP/1.1 ").unwrap();
    status.split(' ').next().unwrap().parse().unwrap()
}

/// Reads `stream` until its peer closes it, in order or not: the bytes that came first.
pub async fn until_closed<S: AsyncRead + Unpin>(stream: &mut S) -> Vec<u8> {
    let mut seen = Vec::new();
    let mut buf = [0_u8; 1024];
    loop {
        match stream.read(&mut buf).await {
            Ok(0) | Err(_) => return seen,
            Ok(read) => seen.extend(buf.iter().take(read)),
        }
    }
}
