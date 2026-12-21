//! `persia inspect container` (ROADMAP 6.6.10): what recovery and replay will read from a container (SPEC §4.3,
//! §4.4, §8.2, §8.6), read-only and without the writer lock, so a live writer may have it open.
//!
//! The output is for people: `key  value` lines for the active superblock slot and what the read-only recovery found,
//! then one row per frame from `wal_start` to the end of the valid frames: its offset, length, `frame_seq`, kind, and
//! whether it lies after `log_end` (not committed: WAL frames synced since the last commit, or a commit cut before its
//! slot write, ROADMAP 6.6.9). A Manifest frame shows the `seq` it holds, and which one the slot names; one whose
//! schema names an analyzer version this build lacks also says which (ROADMAP 10.5.59). With `--id`,
//! then every WAL record of those frames that puts or deletes that document id, and every put whose id cannot be read.
//!
//! A frame the container accepted (its CRC holds) whose payload does not decode is reported on its row, and the rest
//! is still listed: this is a debugging aid, and `persia verify` is the check that fails on such damage.

use std::io::Write;
use std::path::Path;

use anyhow::{Context, Result, bail};
use persia_engine::document::{DecodeError, Document};
use persia_engine::manifest::{MAX_MANIFEST_LEN, Manifest, ManifestError};
use persia_engine::wal::{MAX_CHUNK_LEN, WalOp, WalRecord, decode_chunk};
use persia_format::frame::{FrameKind, ScanEnd};
use persia_storage::container::{Container, FrameRef, Mode};

/// Opens the container at `path` read-only and writes its superblock, frames and (with `id`) the records naming `id`.
pub fn inspect(out: &mut dyn Write, path: &Path, id: Option<&str>) -> Result<()> {
    if !path.is_file() {
        bail!("{} is not a container file", path.display());
    }
    let c = Container::open(path, Mode::ReadOnly)
        .with_context(|| format!("opening {}", path.display()))?;
    write_superblock(out, &c)?;
    write_frames(out, &c)?;
    if let Some(id) = id {
        write_records(out, &c, id)?;
    }
    Ok(())
}

fn write_superblock(out: &mut dyn Write, c: &Container) -> Result<()> {
    let sb = c.superblock();
    let recovery = c.recovery();
    let tail = match &recovery.scan_end {
        ScanEnd::Clean { offset } => format!("clean at {offset}"),
        ScanEnd::TornTail { offset, error } => format!("torn at {offset}: {error}"),
        ScanEnd::Corrupt { offset, .. } => {
            format!(
                "corrupt at {offset} (a read-write open truncates it, quarantining other bytes than zeros and \
                 stale frames first, or refuses to open if a frame there may hold an acknowledged write)"
            )
        }
        ScanEnd::Unsupported { offset, error } => format!("unsupported frame at {offset}: {error}"),
    };
    let rows = [
        ("slot", format!("{:?}", c.active_slot())),
        ("seq", sb.seq.to_string()),
        ("wal_start", sb.wal_start.to_string()),
        ("log_end", sb.log_end.to_string()),
        (
            "manifest",
            format!("offset {} len {}", sb.manifest_off, sb.manifest_len),
        ),
        ("next_frame_seq", sb.next_frame_seq.to_string()),
        ("fence_token", sb.fence_token.to_string()),
        ("end", c.end().to_string()),
        ("tail", tail),
        ("stale_tail", recovery.stale_tail.to_string()),
    ];
    for (key, value) in rows {
        writeln!(out, "{key:<18}{value}")?;
    }
    Ok(())
}

fn write_frames(out: &mut dyn Write, c: &Container) -> Result<()> {
    let sb = c.superblock();
    writeln!(
        out,
        "\n{:>12} {:>10} {:>10}  {:<10} {:<11} note",
        "offset", "len", "frame_seq", "kind", "state"
    )?;
    for f in c.frames() {
        let state = if f.offset >= sb.log_end {
            "uncommitted"
        } else {
            "committed"
        };
        let note = if f.kind == FrameKind::Manifest {
            let committed = if f.offset == sb.manifest_off {
                ", the slot's"
            } else {
                ""
            };
            manifest_note(c, f, committed)
        } else {
            String::new()
        };
        let row = format!(
            "{:>12} {:>10} {:>10}  {:<10} {:<11} {note}",
            f.offset,
            f.len,
            f.frame_seq,
            kind_name(f.kind),
            state
        );
        writeln!(out, "{}", row.trim_end())?;
    }
    Ok(())
}

/// Where a manifest stores its `seq`: after the magic and the `u32` version (SPEC §8.7).
const MANIFEST_SEQ_AT: std::ops::Range<usize> = 8..16;

/// The note of the Manifest frame `f`'s row: the `seq` it holds (and `committed`, which says whether the slot names
/// it), or why it cannot be read. A manifest whose schema names an analyzer version this build lacks is valid (SPEC
/// §6.2.2): the row gives its `seq` and that refusal, not "unreadable" (ROADMAP 10.5.59).
fn manifest_note(c: &Container, f: &FrameRef, committed: &str) -> String {
    let unreadable = |e: anyhow::Error| format!("unreadable{committed}: {}", crate::shown(&e));
    let read = match c.read_frame(f.offset, MAX_MANIFEST_LEN) {
        Ok(read) => read,
        Err(e) => return unreadable(e.into()),
    };
    match Manifest::decode(&read.payload) {
        Ok(manifest) => format!("seq {}{committed}", manifest.seq()),
        Err(e @ ManifestError::UnsupportedAnalyzer { .. }) => {
            // Decode refuses that analyzer only after it has checked the magic, the CRC and the version, and read the
            // `seq` (SPEC §8.7): the bytes there are the manifest's `seq`.
            match stored_seq(&read.payload) {
                Some(seq) => format!("seq {seq}{committed}: {e}"),
                None => unreadable(e.into()),
            }
        }
        Err(e) => unreadable(e.into()),
    }
}

/// The `seq` field of the manifest encoding `payload`, read without decoding the rest.
fn stored_seq(payload: &[u8]) -> Option<u64> {
    let bytes = payload.get(MANIFEST_SEQ_AT)?.try_into().ok()?;
    Some(u64::from_le_bytes(bytes))
}

/// Every put or delete of `id` in the WAL frames from `wal_start` on, in log order.
fn write_records(out: &mut dyn Write, c: &Container, id: &str) -> Result<()> {
    writeln!(
        out,
        "\nrecords of id {id:?}\n{:>12} {:>7}  {:<11} {:<6} collection",
        "frame", "record", "state", "op"
    )?;
    let log_end = c.superblock().log_end;
    for f in c.frames().iter().filter(|f| f.kind == FrameKind::WalChunk) {
        let state = if f.offset >= log_end {
            "uncommitted"
        } else {
            "committed"
        };
        let unreadable = |out: &mut dyn Write, e: anyhow::Error| -> Result<()> {
            writeln!(
                out,
                "{:>12} {:>7}  {state:<11} unreadable: {}",
                f.offset,
                "-",
                crate::shown(&e)
            )?;
            Ok(())
        };
        let payload = match c.read_frame(f.offset, MAX_CHUNK_LEN) {
            Ok(read) => read.payload,
            Err(e) => {
                unreadable(out, e.into())?;
                continue;
            }
        };
        let records = match decode_chunk(&payload) {
            Ok(records) => records,
            Err(e) => {
                unreadable(out, e.into())?;
                continue;
            }
        };
        for (n, record) in records.enumerate() {
            let record = match record {
                Ok(record) => record,
                Err(e) => {
                    // The iterator ends after its first error.
                    unreadable(out, e.into())?;
                    break;
                }
            };
            let named = match names(&record, id) {
                Ok(named) => named,
                Err(e) => {
                    // A put whose id cannot be read may be the one sought; replay would fail on it.
                    writeln!(
                        out,
                        "{:>12} {n:>7}  {state:<11} put    {:?} unreadable id: {e}",
                        f.offset,
                        record.collection()
                    )?;
                    continue;
                }
            };
            if named {
                let op = match record.op() {
                    WalOp::Put => "put",
                    WalOp::Delete => "delete",
                };
                writeln!(
                    out,
                    "{:>12} {n:>7}  {state:<11} {op:<6} {:?}",
                    f.offset,
                    record.collection()
                )?;
            }
        }
    }
    Ok(())
}

/// Whether `record` puts or deletes the document `id`; for a put whose document id cannot be read, why.
fn names(record: &WalRecord<'_>, id: &str) -> Result<bool, DecodeError> {
    match record.op() {
        WalOp::Delete => Ok(record.deleted_id() == Some(id)),
        WalOp::Put => Document::encoded_id(record.payload()).map(|d| d == id),
    }
}

fn kind_name(kind: FrameKind) -> String {
    match kind {
        FrameKind::WalChunk => "wal".to_owned(),
        FrameKind::Segment => "segment".to_owned(),
        FrameKind::Manifest => "manifest".to_owned(),
        FrameKind::Padding => "padding".to_owned(),
        FrameKind::TombstoneSidecar => "tombstones".to_owned(),
        FrameKind::BlobChunk => "blob-chunk".to_owned(),
        FrameKind::BlobIndex => "blob-index".to_owned(),
        FrameKind::Unknown(k) => format!("{:#04x}", k.get()),
    }
}
