//! What the server asks of a peer before it serves it (SPEC §12.3; ROADMAP 13.0.11; ADR-0080).

use crate::config::Config;
use crate::tls::Tls;

/// The server's transport security and authentication (SPEC §12.3). The default asks for nothing: cleartext, and
/// every peer may call everything, which is what the server does on loopback with no flag.
#[derive(Debug, Clone)]
pub struct Security {
    /// TLS on every connection (`--tls-cert`, `--tls-key`). Without it the port serves cleartext only.
    pub tls: Option<Tls>,
}

impl Default for Security {
    fn default() -> Self {
        Self::NONE
    }
}

impl Security {
    /// Nothing asked of a peer: cleartext and no authentication.
    pub const NONE: Self = Self { tls: None };
    /// What the flags ask for, with every file they name read (SPEC §14): once, here, before the server binds.
    ///
    /// # Errors
    /// A file that cannot be read or that breaks its rule. The message names the flag and the path, and nothing of
    /// what the file holds.
    pub fn from_config(config: &Config) -> anyhow::Result<Self> {
        let tls = match (&config.tls_cert, &config.tls_key) {
            (Some(cert), Some(key)) => Some(Tls::from_files(cert, key)?),
            // The flags come together or not at all: a usage error before this (`Config`).
            _ => None,
        };
        Ok(Self { tls })
    }
}
