//! The writer lease of a database on an object store (SPEC §11.3, ADR-0081, ADR-0083): the object `LEASE`, which keeps
//! a second writer from opening and gives every writer a fence token of its own.
//!
//! The lease only keeps writers from fighting, and trusts clocks to do it. What makes two writers safe is the commit
//! (SPEC §10.4), which trusts none: it needs from here only that no two opens ever hold the same fence token.
//!
//! [`LeaseRecord`] is the object's encoding, 52 bytes, little-endian:
//!
//! ```text
//! 0   4  magic        bytes "PLSE" (0x50 0x4C 0x53 0x45)
//! 4   4  version      u32 = 1 (the encoding)
//! 8   16 holder_id    u128 (random for each open)
//! 24  8  fence_token  u64  (1..2^32)
//! 32  8  renewal      u64  (≥ 1; one more in every version of the object)
//! 40  8  expires_at   u64  (milliseconds since the Unix epoch; 0: released)
//! 48  4  crc32c       u32  over every byte before it
//! ```
//!
//! ```
//! use persia_engine::lease::LeaseRecord;
//!
//! let record = LeaseRecord::new(7, 1, 1, 1_798_761_600_000)?;
//! assert_eq!(LeaseRecord::decode(&record.encode())?, record);
//! # Ok::<(), persia_engine::lease::LeaseRecordError>(())
//! ```

mod holder;

pub use holder::{LeaseError, LeaseOptions, WriterLease};

use persia_format::checksum::crc32c;
use persia_format::{Reader, Writer};

/// The lease's key (SPEC §10.4).
pub const LEASE_KEY: &str = "LEASE";
/// `"PLSE"`: the first bytes of every lease.
pub const MAGIC: [u8; 4] = *b"PLSE";
/// The encoding version this build writes and reads.
pub const VERSION: u32 = 1;
/// Fence tokens are below this: a sidecar's version holds one in its high half (SPEC §10.4).
pub const TOKEN_LIMIT: u64 = 1 << 32;

/// Everything before the checksum.
const COVERED_LEN: usize = 48;
/// The CRC32C trailer.
const TRAILER_LEN: usize = 4;

/// Why a lease could not be decoded or built.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum LeaseRecordError {
    /// The bytes are not a valid lease.
    #[error("corrupt writer lease: {what}")]
    Corrupt {
        /// What was wrong.
        what: &'static str,
    },
    /// An encoding version above the one this build reads.
    #[error("writer lease encoding version {version} (this build reads {VERSION})")]
    UnsupportedVersion {
        /// The version read.
        version: u32,
    },
    /// A lease the rules of SPEC §11.3 do not allow was to be built.
    #[error("invalid writer lease: {what}")]
    Invalid {
        /// The rule it breaks.
        what: &'static str,
    },
}

impl LeaseRecordError {
    /// Whether stored bytes are corrupt, as opposed to a newer format or a rejected build.
    pub fn is_corruption(&self) -> bool {
        matches!(self, Self::Corrupt { .. })
    }
}

/// One version of the lease (see the module docs).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LeaseRecord {
    holder_id: u128,
    fence_token: u64,
    renewal: u64,
    expires_at: u64,
}

/// The rule a record's numbers break, if any.
fn broken_rule(fence_token: u64, renewal: u64) -> Option<&'static str> {
    if fence_token == 0 || fence_token >= TOKEN_LIMIT {
        Some("a fence token outside 1..2^32")
    } else if renewal == 0 {
        Some("renewal 0")
    } else {
        None
    }
}

impl LeaseRecord {
    /// The lease of `holder_id` under `fence_token`, its object's version number `renewal`, until `expires_at`
    /// (milliseconds since the Unix epoch; 0 for a released one).
    ///
    /// # Errors
    /// [`LeaseRecordError::Invalid`] for a fence token outside `1..2^32`, or renewal 0.
    pub fn new(
        holder_id: u128,
        fence_token: u64,
        renewal: u64,
        expires_at: u64,
    ) -> Result<Self, LeaseRecordError> {
        match broken_rule(fence_token, renewal) {
            Some(what) => Err(LeaseRecordError::Invalid { what }),
            None => Ok(Self {
                holder_id,
                fence_token,
                renewal,
                expires_at,
            }),
        }
    }

    /// The open that wrote it.
    pub fn holder_id(&self) -> u128 {
        self.holder_id
    }

    /// Its holder's fence token.
    pub fn fence_token(&self) -> u64 {
        self.fence_token
    }

    /// How many versions of the object there were, this one included.
    pub fn renewal(&self) -> u64 {
        self.renewal
    }

    /// When it ends by its holder's clock, in milliseconds since the Unix epoch; 0 when it was released.
    pub fn expires_at(&self) -> u64 {
        self.expires_at
    }

    /// The encoding (see the module docs).
    pub fn encode(&self) -> Vec<u8> {
        let mut w = Writer::new();
        w.write_bytes(&MAGIC);
        w.write_u32(VERSION);
        w.write_u128(self.holder_id);
        w.write_u64(self.fence_token);
        w.write_u64(self.renewal);
        w.write_u64(self.expires_at);
        let crc = crc32c(w.as_slice());
        w.write_u32(crc);
        w.into_inner()
    }

    /// Decodes a lease: the magic, the CRC32C trailer, the version, the length, then the fields.
    ///
    /// # Errors
    /// [`LeaseRecordError::Corrupt`] for anything SPEC §11.3 does not allow; [`LeaseRecordError::UnsupportedVersion`]
    /// for a newer encoding.
    pub fn decode(bytes: &[u8]) -> Result<Self, LeaseRecordError> {
        let corrupt = |what| LeaseRecordError::Corrupt { what };
        if bytes.get(..4) != Some(&MAGIC[..]) {
            return Err(corrupt("not a writer lease (bad magic)"));
        }
        // The trailer ends every version's encoding, whatever its length, so a damaged version reads as corruption.
        let (covered, trailer) = bytes
            .len()
            .checked_sub(TRAILER_LEN)
            .and_then(|end| bytes.split_at_checked(end))
            .ok_or(corrupt("too short"))?;
        let eof = |_| corrupt("too short");
        if Reader::new(trailer).read_u32().map_err(eof)? != crc32c(covered) {
            return Err(corrupt("checksum mismatch"));
        }
        let mut r = Reader::new(covered.get(4..).unwrap_or_default());
        match r.read_u32().map_err(eof)? {
            0 => return Err(corrupt("encoding version 0")),
            VERSION => {}
            version => return Err(LeaseRecordError::UnsupportedVersion { version }),
        }
        if covered.len() != COVERED_LEN {
            return Err(corrupt("not the length of its encoding version"));
        }
        let holder_id = r.read_u128().map_err(eof)?;
        let fence_token = r.read_u64().map_err(eof)?;
        let renewal = r.read_u64().map_err(eof)?;
        let expires_at = r.read_u64().map_err(eof)?;
        if let Some(what) = broken_rule(fence_token, renewal) {
            return Err(corrupt(what));
        }
        Ok(Self {
            holder_id,
            fence_token,
            renewal,
            expires_at,
        })
    }
}
