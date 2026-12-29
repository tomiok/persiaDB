//! What the server asks of a peer before it serves it (SPEC §12.3; ROADMAP 13.0.11; ADR-0080).

use tonic::codegen::http::HeaderMap;

use crate::api_keys::{ApiKeys, Presented, presented};
use crate::config::Config;
use crate::tls::Tls;

/// The server's transport security and authentication (SPEC §12.3). The default asks for nothing: cleartext, and
/// every peer may call everything, which is what the server does on loopback with no flag.
#[derive(Debug, Clone)]
pub struct Security {
    /// TLS on every connection (`--tls-cert`, `--tls-key`). Without it the port serves cleartext only.
    pub tls: Option<Tls>,
    /// The API keys (`--api-keys-file`): with them every call carries one. Without them no call needs a key.
    pub api_keys: Option<ApiKeys>,
}

impl Default for Security {
    fn default() -> Self {
        Self::NONE
    }
}

impl Security {
    /// Nothing asked of a peer: cleartext and no authentication.
    pub const NONE: Self = Self {
        tls: None,
        api_keys: None,
    };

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
        let api_keys = match &config.api_keys_file {
            Some(path) => Some(ApiKeys::from_file(path)?),
            None => None,
        };
        Ok(Self { tls, api_keys })
    }

    /// Whether a call must show something: a key. The listen rule asks (SPEC §12.3).
    #[must_use]
    pub const fn authenticates(&self) -> bool {
        self.api_keys.is_some()
    }
}

/// Why a call was refused as unauthenticated (SPEC §12.3). The status says none of it: the cause goes to the log,
/// at `debug`, by its kind and never with what the call carried.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Refused {
    /// The call has no `authorization` header.
    Missing,
    /// The header is not `Bearer` and a key within the rule, or there are several.
    Malformed,
    /// The key is none of the server's.
    Unknown,
}

impl Refused {
    /// The cause's kind, for the log: a fixed text.
    pub(crate) const fn kind(self) -> &'static str {
        match self {
            Self::Missing => "no authorization header",
            Self::Malformed => "a malformed authorization header",
            Self::Unknown => "an unknown key",
        }
    }
}

/// What the request-id service checks of each call (SPEC §12.3): the part of [`Security`] that is about a call,
/// the handshake being the listener's.
#[derive(Debug, Clone, Default)]
pub(crate) struct Auth {
    keys: Option<ApiKeys>,
}

impl Auth {
    /// The checks `security` asks for.
    pub(crate) fn of(security: &Security) -> Self {
        Self {
            keys: security.api_keys.clone(),
        }
    }

    /// Whether a call with these headers may run (SPEC §12.3): with keys, it carries one of them.
    pub(crate) fn check(&self, headers: &HeaderMap) -> Result<(), Refused> {
        let Some(keys) = &self.keys else {
            return Ok(());
        };
        match presented(headers) {
            Presented::Absent => Err(Refused::Missing),
            Presented::Malformed => Err(Refused::Malformed),
            Presented::Key(key) if keys.admits(key) => Ok(()),
            Presented::Key(_) => Err(Refused::Unknown),
        }
    }
}
