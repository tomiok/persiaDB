//! One object of the log of a database in an object store (SPEC §10.4 "The log", ADR-0082): a header that says whose it
//! is, then a WAL chunk (SPEC §8.2.1), or nothing for a fence.
//!
//! The header, 36 bytes, little-endian:
//!
//! ```text
//! 0   4  magic        bytes "PWLO" (0x50 0x57 0x4C 0x4F)
//! 4   4  version      u32 = 1 (the encoding)
//! 8   8  fence_token  u64  (1..2^32: its writer's)
//! 16  8  n            u64  (the one in its key, wal/<n:020>.wal)
//! 24  4  kind         u32  (1 = records, 2 = fence)
//! 28  4  payload_crc  u32  CRC32C of every byte after the header
//! 32  4  crc32c       u32  over the 32 bytes before it
//! ```
//!
//! The header is checked without the payload, since an open reads only the newest object's. The payload has a checksum
//! here because a chunk's own covers its records and not its head, which locally the frame's does.
//!
//! ```
//! use persia_engine::wal::{LogHeader, LogKind, LogObject, WalRecord, encode_chunk};
//!
//! let chunk = encode_chunk(&[WalRecord::delete("notes", "n1")?])?;
//! let bytes = LogObject::records(3, 7, &chunk)?.encode();
//! let object = LogObject::decode(&bytes)?;
//! assert_eq!((object.fence_token(), object.n()), (3, 7));
//! assert_eq!(object.chunk(), Some(&chunk[..]));
//! assert_eq!(LogHeader::decode(&bytes[..LogHeader::LEN])?.kind(), LogKind::Records);
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```

use persia_format::checksum::crc32c;
use persia_format::{Reader, Writer};

use super::MAX_CHUNK_LEN;
use crate::lease::TOKEN_LIMIT;

/// `"PWLO"`: the first bytes of every log object.
pub const LOG_MAGIC: [u8; 4] = *b"PWLO";
/// The encoding version this build writes and reads.
pub const LOG_VERSION: u32 = 1;

const KIND_RECORDS: u32 = 1;
const KIND_FENCE: u32 = 2;

/// Why a log object could not be decoded or built.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum LogObjectError {
    /// The bytes are not a valid log object.
    #[error("corrupt log object: {what}")]
    Corrupt {
        /// What was wrong.
        what: &'static str,
    },
    /// An encoding version above the one this build reads.
    #[error("log object encoding version {version} (this build reads {LOG_VERSION})")]
    UnsupportedVersion {
        /// The version read.
        version: u32,
    },
    /// An object the rules of SPEC §10.4 do not allow was to be built.
    #[error("invalid log object: {what}")]
    Invalid {
        /// The rule it breaks.
        what: &'static str,
    },
}

impl LogObjectError {
    /// Whether stored bytes are corrupt, as opposed to a newer format or a rejected build.
    pub fn is_corruption(&self) -> bool {
        matches!(self, Self::Corrupt { .. })
    }
}

/// What a log object holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogKind {
    /// A chunk of records.
    Records,
    /// Nothing: a new writer made it so that no earlier one can use its key (ADR-0082).
    Fence,
}

/// The head of a log object (see the module docs).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LogHeader {
    fence_token: u64,
    n: u64,
    kind: LogKind,
    payload_crc: u32,
}

impl LogHeader {
    /// Its length in bytes.
    pub const LEN: usize = 36;
    /// What its checksum covers.
    const COVERED_LEN: usize = 32;

    /// The fence token of the writer that made the object.
    pub fn fence_token(&self) -> u64 {
        self.fence_token
    }

    /// The object's place in the log, which is also in its key.
    pub fn n(&self) -> u64 {
        self.n
    }

    /// What follows the header.
    pub fn kind(&self) -> LogKind {
        self.kind
    }

    /// Decodes the header at the start of `bytes`: the magic, its checksum, the version, then the fields. In every
    /// version the checksum is where it is in this one, so a damaged version reads as corruption.
    ///
    /// # Errors
    /// [`LogObjectError::Corrupt`] for anything SPEC §10.4 does not allow; [`LogObjectError::UnsupportedVersion`] for a
    /// newer encoding.
    pub fn decode(bytes: &[u8]) -> Result<Self, LogObjectError> {
        let corrupt = |what| LogObjectError::Corrupt { what };
        let eof = |_| corrupt("too short");
        if bytes.get(..4) != Some(&LOG_MAGIC[..]) {
            return Err(corrupt("not a log object (bad magic)"));
        }
        let (covered, rest) = bytes
            .split_at_checked(Self::COVERED_LEN)
            .ok_or(corrupt("too short"))?;
        if Reader::new(rest).read_u32().map_err(eof)? != crc32c(covered) {
            return Err(corrupt("header checksum mismatch"));
        }
        let mut r = Reader::new(covered.get(4..).unwrap_or_default());
        match r.read_u32().map_err(eof)? {
            0 => return Err(corrupt("encoding version 0")),
            LOG_VERSION => {}
            version => return Err(LogObjectError::UnsupportedVersion { version }),
        }
        let fence_token = r.read_u64().map_err(eof)?;
        if !is_token(fence_token) {
            return Err(corrupt(TOKEN_RULE));
        }
        let n = r.read_u64().map_err(eof)?;
        let kind = match r.read_u32().map_err(eof)? {
            KIND_RECORDS => LogKind::Records,
            KIND_FENCE => LogKind::Fence,
            _ => return Err(corrupt("an unknown kind")),
        };
        let payload_crc = r.read_u32().map_err(eof)?;
        Ok(Self {
            fence_token,
            n,
            kind,
            payload_crc,
        })
    }

    fn encode(&self) -> Writer {
        let mut w = Writer::new();
        w.write_bytes(&LOG_MAGIC);
        w.write_u32(LOG_VERSION);
        w.write_u64(self.fence_token);
        w.write_u64(self.n);
        w.write_u32(match self.kind {
            LogKind::Records => KIND_RECORDS,
            LogKind::Fence => KIND_FENCE,
        });
        w.write_u32(self.payload_crc);
        let crc = crc32c(w.as_slice());
        w.write_u32(crc);
        w
    }
}

const TOKEN_RULE: &str = "a fence token outside 1..2^32";

fn is_token(fence_token: u64) -> bool {
    (1..TOKEN_LIMIT).contains(&fence_token)
}

/// One object of the log: borrowed from the caller when written, from its bytes when read (see the module docs).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LogObject<'a> {
    header: LogHeader,
    payload: &'a [u8],
}

impl<'a> LogObject<'a> {
    /// The longest object: a header and the longest chunk.
    pub const MAX_LEN: usize = LogHeader::LEN + MAX_CHUNK_LEN;

    /// The object `n` of the writer with `fence_token`, which holds `chunk` ([`encode_chunk`](super::encode_chunk)).
    ///
    /// # Errors
    /// [`LogObjectError::Invalid`] for a fence token outside `1..2^32`, or a chunk that is empty or longer than
    /// [`MAX_CHUNK_LEN`]. Nothing else of the chunk is checked.
    pub fn records(fence_token: u64, n: u64, chunk: &'a [u8]) -> Result<Self, LogObjectError> {
        if chunk.is_empty() || chunk.len() > MAX_CHUNK_LEN {
            return Err(LogObjectError::Invalid {
                what: "a chunk that is empty or too long",
            });
        }
        Self::build(fence_token, n, LogKind::Records, chunk)
    }

    /// The fence at `n` of the writer with `fence_token`.
    ///
    /// # Errors
    /// [`LogObjectError::Invalid`] for a fence token outside `1..2^32`.
    pub fn fence(fence_token: u64, n: u64) -> Result<Self, LogObjectError> {
        Self::build(fence_token, n, LogKind::Fence, &[])
    }

    fn build(
        fence_token: u64,
        n: u64,
        kind: LogKind,
        payload: &'a [u8],
    ) -> Result<Self, LogObjectError> {
        if !is_token(fence_token) {
            return Err(LogObjectError::Invalid { what: TOKEN_RULE });
        }
        let header = LogHeader {
            fence_token,
            n,
            kind,
            payload_crc: crc32c(payload),
        };
        Ok(Self { header, payload })
    }

    /// The fence token of the writer that made it.
    pub fn fence_token(&self) -> u64 {
        self.header.fence_token
    }

    /// Its place in the log.
    pub fn n(&self) -> u64 {
        self.header.n
    }

    /// The chunk it holds; `None` for a fence.
    pub fn chunk(&self) -> Option<&'a [u8]> {
        match self.header.kind {
            LogKind::Records => Some(self.payload),
            LogKind::Fence => None,
        }
    }

    /// The encoding: the header, then the chunk.
    pub fn encode(&self) -> Vec<u8> {
        let mut w = self.header.encode();
        w.write_bytes(self.payload);
        w.into_inner()
    }

    /// Decodes a whole object: its length, its header, then the payload's checksum. The chunk itself is not decoded
    /// ([`decode_chunk`](super::decode_chunk) does).
    ///
    /// # Errors
    /// As [`LogHeader::decode`].
    pub fn decode(bytes: &'a [u8]) -> Result<Self, LogObjectError> {
        let corrupt = |what| Err(LogObjectError::Corrupt { what });
        if bytes.len() > Self::MAX_LEN {
            return corrupt("longer than a log object can be");
        }
        let header = LogHeader::decode(bytes)?;
        let payload = bytes.get(LogHeader::LEN..).unwrap_or_default();
        if crc32c(payload) != header.payload_crc {
            return corrupt("payload checksum mismatch");
        }
        match (header.kind, payload.is_empty()) {
            (LogKind::Records, true) => corrupt("no chunk"),
            (LogKind::Fence, false) => corrupt("a fence with a payload"),
            _ => Ok(Self { header, payload }),
        }
    }
}
