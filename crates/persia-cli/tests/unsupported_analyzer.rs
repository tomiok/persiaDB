//! A database one of whose collections is at a version of a built-in analyzer the build lacks is refused whole, as
//! unsupported, with a message that names the field and the analyzer (SPEC §6.2.2, ADR-0025; ROADMAP 10.5.19).
//!
//! This is what a build released before an analyzer got a new version shows for a database a newer build wrote:
//! `0.1.0-alpha`, which has `es@1` only, answers a database created after the move to Unicode 18.0.0 (`es@2`) with
//! this message. No build can write a version it lacks, so the test writes a database at `es@1` (a superseded version
//! stays available, so the test names no current version) and rewrites the stored version to `es@9`, a version no
//! build has, sealing the manifest and its frame again: the file is then the one a later build would have written.
//!
//! Invariant: every command that opens a database (`persia stats`, `verify`, `search`, `dump documents`, `import`,
//! `compact` and `gc`) exits with status 1 on such a file, writes nothing to standard output, and says on standard
//! error which field uses which analyzer, once: the cause and each piece of context appear one time (ROADMAP
//! 10.5.52); the engine's open fails with `ManifestError::UnsupportedAnalyzer`, never with corruption; `persia`'s
//! open reports `ErrorCode::Unsupported`; `persia inspect container`, which reads the container only, gives each
//! manifest frame's `seq` and the analyzer the build lacks, without "unreadable" (ROADMAP 10.5.59); and the file is
//! left as it was.

#![allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::too_many_lines)] // Tests: inputs are fixed.

use std::path::Path;
use std::process::{Command, Output};

use persia_engine::db::{Database, DatabaseError, DatabaseOptions};
use persia_engine::manifest::ManifestError;
use persia_format::Writer;
use persia_format::block::Compression;
use persia_format::checksum::crc32c;
use persia_format::frame::{FrameKind, FrameScanner, encode_frame};
use persia_format::superblock::FIRST_FRAME_OFFSET;

fn persia(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_persia"))
        .args(args)
        .output()
        .unwrap()
}

/// Rewrites the analyzer stored as `from` to `to`, of the same length, in every manifest of the database at `path`,
/// and returns how many manifests it changed. A manifest ends with the CRC-32C of what precedes it (SPEC §8.7) and
/// sits in a frame with a checksum of its own (SPEC §4.4): both are computed again, so nothing but the analyzer's
/// version tells the file from one this build wrote.
fn rewrite_stored_analyzer(path: &Path, from: &str, to: &str) -> usize {
    assert_eq!(from.len(), to.len(), "the frame keeps its length");
    let needle = format!(r#""analyzer":"{from}""#);
    let replacement = format!(r#""analyzer":"{to}""#);
    let mut bytes = std::fs::read(path).unwrap();
    let start = usize::try_from(FIRST_FRAME_OFFSET).unwrap();
    let mut rewritten = Vec::new();
    for frame in FrameScanner::new(&bytes[start..], FIRST_FRAME_OFFSET) {
        if frame.kind() != FrameKind::Manifest {
            continue;
        }
        assert!(!frame.is_compressed(), "a manifest is stored as it is");
        let mut manifest = frame.stored_payload().to_vec();
        let Some(at) = manifest
            .windows(needle.len())
            .position(|window| window == needle.as_bytes())
        else {
            continue;
        };
        manifest[at..at + needle.len()].copy_from_slice(replacement.as_bytes());
        let body = manifest.len() - 4;
        let crc = crc32c(&manifest[..body]);
        manifest[body..].copy_from_slice(&crc.to_le_bytes());
        let mut sealed = Writer::with_base_offset(frame.offset());
        encode_frame(
            &mut sealed,
            FrameKind::Manifest,
            frame.frame_seq(),
            &manifest,
            Compression::None,
        )
        .unwrap();
        assert_eq!(u64::try_from(sealed.len()).unwrap(), frame.total_len());
        rewritten.push((
            usize::try_from(frame.offset()).unwrap(),
            sealed.as_slice().to_vec(),
        ));
    }
    for (offset, frame) in &rewritten {
        bytes[*offset..*offset + frame.len()].copy_from_slice(frame);
    }
    std::fs::write(path, bytes).unwrap();
    rewritten.len()
}

#[test]
fn a_database_at_an_analyzer_version_the_build_lacks_is_refused_as_unsupported() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("new.persia");
    let schema = dir.path().join("schema.json");
    let docs = dir.path().join("docs.jsonl");
    std::fs::write(
        &schema,
        r#"{"name": "notes", "fields": {
            "title": {"type": "text", "positions": true},
            "body": {"type": "text", "analyzer": "es@1"}
        }}"#,
    )
    .unwrap();
    // A second collection with no text field, which sorts after `notes` (so `notes` stays at offset 40): the whole
    // database is refused, this collection too.
    let other_schema = dir.path().join("other.json");
    std::fs::write(
        &other_schema,
        r#"{"name": "other", "fields": {"sku": {"type": "keyword"}}}"#,
    )
    .unwrap();
    let other_docs = dir.path().join("other.jsonl");
    std::fs::write(&other_docs, "{\"id\": \"1\", \"sku\": \"AB-12\"}\n").unwrap();
    std::fs::write(
        &docs,
        "{\"id\": \"1\", \"title\": \"lamp\", \"body\": \"una lámpara\"}\n",
    )
    .unwrap();
    let file = path.to_str().unwrap();
    let import = persia(&[
        "import",
        file,
        "--collection",
        "notes",
        "--schema",
        schema.to_str().unwrap(),
        "--input",
        docs.to_str().unwrap(),
    ]);
    assert!(import.status.success(), "{import:?}");
    let import = persia(&[
        "import",
        file,
        "--collection",
        "other",
        "--schema",
        other_schema.to_str().unwrap(),
        "--input",
        other_docs.to_str().unwrap(),
    ]);
    assert!(import.status.success(), "{import:?}");
    let sound = persia(&["verify", file]);
    assert!(sound.status.success(), "{sound:?}");

    // `es@9` stands for a version no build has; one digit, so the manifest keeps its length.
    let manifests = rewrite_stored_analyzer(&path, "es@1", "es@9");
    assert!(manifests > 0, "no manifest stores es@1");
    let written = std::fs::read(&path).unwrap();

    let lacks = r#"collection schema at offset 40: field "body" uses analyzer "es@9", which this build lacks"#;
    let refusal = format!("manifest: {lacks}");
    let input = docs.to_str().unwrap();
    let opening = format!("opening {file}");
    let gc_opening = format!(
        "opening {file} (an analyzer version this build of persia gc lacks: collect it with a newer build)"
    );
    // Every command that opens a database: the read-only ones, those of the embedded API (`search`, `import`) and the
    // writers (`compact`, `gc`). `inspect container` and `container sweep` open the container only and do not fail on
    // the schemas (`inspect container` shows the refusal in the manifest frames' rows, below).
    for (command, context) in [
        (vec!["stats", file], &opening),
        (vec!["verify", file], &opening),
        (
            vec!["search", file, "--collection", "notes", "--query", "lamp"],
            &opening,
        ),
        (
            vec!["search", file, "--collection", "other", "--query", "AB-12"],
            &opening,
        ),
        (
            vec!["dump", "documents", file, "--collection", "notes"],
            &opening,
        ),
        (
            vec!["import", file, "--collection", "notes", "--input", input],
            &opening,
        ),
        (vec!["compact", file], &opening),
        (vec!["gc", file], &gc_opening),
    ] {
        let out = persia(&command);
        let stderr = String::from_utf8(out.stderr).unwrap();
        assert_eq!(out.status.code(), Some(1), "{command:?}: {stderr}");
        assert_eq!(out.stdout, b"", "{command:?}");
        // The cause once, and each piece of context once (ROADMAP 10.5.52): before it, the chain of causes printed
        // the sentence two or three times, and `opening <path>` twice for `search` and `import`.
        assert_eq!(
            stderr.matches("which this build lacks").count(),
            1,
            "{command:?}: {stderr}"
        );
        assert_eq!(
            stderr,
            format!("persia: {context}: {refusal}\n"),
            "{command:?}"
        );
        // Unsupported, not damage: the file is sound, and a newer build opens it.
        assert!(!stderr.contains("corrupt"), "{command:?}: {stderr}");
    }

    // The whole database is refused, by the manifest, before any collection is read (SPEC §6.2.2).
    let engine = Database::open(&path, DatabaseOptions::default()).unwrap_err();
    assert!(
        matches!(
            &engine,
            DatabaseError::Manifest(ManifestError::UnsupportedAnalyzer { offset: 40, field, analyzer })
                if field == "body" && analyzer == "es@9"
        ),
        "{engine:?}"
    );
    // Its message ends with the cause, so the cause is not also its `source()` (ROADMAP 10.5.52).
    assert_eq!(engine.to_string(), refusal);
    assert!(std::error::Error::source(&engine).is_none(), "{engine:?}");
    let facade = persia::Db::open(&path).unwrap_err();
    assert_eq!(facade.code(), persia::ErrorCode::Unsupported, "{facade}");
    assert_eq!(facade.to_string(), format!("opening {file}: {refusal}"));

    // `inspect container` opens the container only. The manifest is valid, from a newer build (SPEC §6.2.2): each
    // manifest frame's row gives the `seq` it holds and the analyzer the build lacks, and none reads "unreadable"
    // (ROADMAP 10.5.59). The slot's row holds the superblock's `seq`.
    let inspect = persia(&["inspect", "container", file]);
    assert!(inspect.status.success(), "{inspect:?}");
    let stdout = String::from_utf8(inspect.stdout).unwrap();
    let slot_seq = stdout
        .lines()
        .find_map(|line| line.strip_prefix("seq "))
        .unwrap()
        .trim();
    // A row: offset, len, frame_seq, kind, state, then the note.
    let notes: Vec<&str> = stdout
        .lines()
        .filter_map(|line| {
            let mut columns = line.split_whitespace();
            (columns.nth(3) == Some("manifest")).then(|| {
                let state = columns.next().unwrap();
                line.split_once(state).unwrap().1.trim_start()
            })
        })
        .collect();
    assert!(!notes.is_empty(), "{stdout}");
    for note in &notes {
        assert!(note.starts_with("seq "), "{stdout}");
        assert!(!note.contains("unreadable"), "{stdout}");
    }
    assert!(
        notes.contains(&format!("seq {slot_seq}, the slot's: {lacks}").as_str()),
        "{stdout}"
    );

    // A refused open writes nothing.
    assert_eq!(std::fs::read(&path).unwrap(), written);
}
