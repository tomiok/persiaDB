//! The `persia` binary's maintenance commands, end to end (ROADMAP 2.3.8, 2.4.19, 6.6.3; ADR-0019): output lines,
//! what is removed and kept, `verify` on sound and corrupt databases, and the errors for a missing path or a
//! container a writer holds.

#![allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::too_many_lines)]

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use persia_storage::container::{Container, Mode};

/// Serializes the tests of this binary. A test that spawns `persia` forks, and a forked child holds copies of every
/// descriptor the parent had open until it execs, flock included: a container another test had open at that moment
/// would then look locked, to that test and to the `persia` it runs.
static SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn serial() -> std::sync::MutexGuard<'static, ()> {
    SERIAL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn persia(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_persia"))
        .args(args)
        .output()
        .unwrap()
}

fn path_arg(p: &Path) -> &str {
    p.to_str().unwrap()
}

/// `(action, kind, state, file name)` of each output line.
fn lines(out: &Output) -> Vec<(String, String, String, String)> {
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let mut v: Vec<_> = String::from_utf8(out.stdout.clone())
        .unwrap()
        .lines()
        .map(|l| {
            let f: Vec<&str> = l.split('\t').collect();
            assert_eq!(f.len(), 4, "{l}");
            let name = Path::new(f[3]).file_name().unwrap().to_string_lossy();
            (f[0].into(), f[1].into(), f[2].into(), name.into_owned())
        })
        .collect();
    v.sort();
    v
}

fn row(action: &str, kind: &str, state: &str, name: &str) -> (String, String, String, String) {
    (action.into(), kind.into(), state.into(), name.into())
}

const TMP: &str = "app.persia.compact.0123456789abcdef.3";
const QUARANTINE: &str = "app.persia.quarantine.0000000000003028.0123456789abcdef.1";

/// A container with a stale compaction file and a quarantine copy beside it, canonical paths.
fn container() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let root = std::fs::canonicalize(dir.path()).unwrap();
    let path = root.join("app.persia");
    drop(Container::create(&path).unwrap());
    std::fs::write(root.join(TMP), b"half a container").unwrap();
    std::fs::write(root.join(QUARANTINE), b"a corrupt tail").unwrap();
    std::fs::write(root.join("notes.txt"), b"not ours").unwrap();
    (dir, path)
}

#[test]
fn container_files_lists_and_removes_nothing() {
    let _serial = serial();
    let (_dir, path) = container();
    let out = persia(&["container", "files", path_arg(&path)]);
    assert_eq!(
        lines(&out),
        [
            row("found", "quarantine", "free", QUARANTINE),
            row("found", "temporary", "free", TMP),
        ]
    );
    assert!(path.with_file_name(TMP).exists());
}

#[test]
fn container_sweep_keeps_quarantine_unless_asked() {
    let _serial = serial();
    let (_dir, path) = container();
    let out = persia(&["container", "sweep", path_arg(&path)]);
    assert_eq!(
        lines(&out),
        [
            row("kept", "quarantine", "free", QUARANTINE),
            row("removed", "temporary", "free", TMP),
        ]
    );
    assert!(!path.with_file_name(TMP).exists());
    assert!(path.with_file_name(QUARANTINE).exists());

    let out = persia(&["container", "sweep", "--quarantine", path_arg(&path)]);
    assert_eq!(
        lines(&out),
        [row("removed", "quarantine", "free", QUARANTINE)]
    );
    assert!(!path.with_file_name(QUARANTINE).exists());
    assert!(path.with_file_name("notes.txt").exists());
    // The container itself is intact.
    Container::open(&path, Mode::ReadOnly).unwrap();
}

/// ROADMAP 9.2.10: the blob pack's stale temporary files (`<name>.persia.blobs.tmp.*`, lowercase hex) are listed and
/// swept with the container's, under the pack's writer lock, whose file the sweep creates and keeps; the lease directory
/// is listed and never touched. While a pack writer (another process: this test) holds the lock, they are in use and
/// kept.
#[test]
fn container_sweep_removes_the_packs_stale_temporary_files_unless_its_writer_lives() {
    const PACK_TMP: &str = "app.persia.blobs.tmp.0123456789abcdef.2";
    // Not the pack's name (`g` is not hex). Uppercase alone is the same file on a case-insensitive volume.
    const NOT_OURS: &str = "app.persia.blobs.tmp.0123456789abcdeg.2";
    let _serial = serial();
    let (_dir, path) = container();
    let leases = path.with_file_name("app.persia.blobs.leases");
    std::fs::create_dir(&leases).unwrap();
    std::fs::write(leases.join("0123456789abcdef0123456789abcdef.lease"), b"").unwrap();
    let lock = path.with_file_name("app.persia.blobs.lock");
    std::fs::write(&lock, b"").unwrap();
    let held = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(&lock)
        .unwrap();
    held.try_lock().unwrap();
    for name in [PACK_TMP, NOT_OURS] {
        std::fs::write(path.with_file_name(name), b"a crashed pack rewrite").unwrap();
    }
    assert_eq!(
        lines(&persia(&["container", "files", path_arg(&path)])),
        [
            row("found", "leases", "unknown", "app.persia.blobs.leases"),
            row("found", "lock", "in-use", "app.persia.blobs.lock"),
            row("found", "quarantine", "free", QUARANTINE),
            row("found", "temporary", "free", TMP),
            row("found", "temporary", "in-use", PACK_TMP),
        ]
    );
    let out = persia(&["container", "sweep", path_arg(&path)]);
    assert_eq!(
        lines(&out),
        [
            row("kept", "leases", "unknown", "app.persia.blobs.leases"),
            row("kept", "lock", "in-use", "app.persia.blobs.lock"),
            row("kept", "quarantine", "free", QUARANTINE),
            row("kept", "temporary", "in-use", PACK_TMP),
            row("removed", "temporary", "free", TMP),
        ]
    );
    assert!(path.with_file_name(PACK_TMP).exists());
    held.unlock().unwrap();
    drop(held);
    let out = persia(&["container", "sweep", path_arg(&path)]);
    assert_eq!(
        lines(&out),
        [
            row("kept", "leases", "unknown", "app.persia.blobs.leases"),
            row("kept", "lock", "free", "app.persia.blobs.lock"),
            row("kept", "quarantine", "free", QUARANTINE),
            row("removed", "temporary", "free", PACK_TMP),
        ]
    );
    assert!(!path.with_file_name(PACK_TMP).exists());
    assert!(
        path.with_file_name(NOT_OURS).exists(),
        "not a name the pack makes"
    );
    assert!(lock.exists(), "the lock file is never removed");
    assert!(
        leases
            .join("0123456789abcdef0123456789abcdef.lease")
            .exists()
    );
}

#[cfg(unix)]
#[test]
fn container_sweep_fails_while_a_writer_holds_the_container() {
    let _serial = serial();
    let (_dir, path) = container();
    let writer = Container::open(&path, Mode::ReadWrite).unwrap();
    let out = persia(&["container", "sweep", path_arg(&path)]);
    assert!(!out.status.success());
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("is open by a writer"), "{err}");
    assert!(path.with_file_name(TMP).exists());
    drop(writer);
}

#[test]
fn missing_paths_are_errors_and_create_nothing() {
    let _serial = serial();
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("missing");
    for args in [
        vec!["container", "files", path_arg(&missing)],
        vec!["container", "sweep", path_arg(&missing)],
        vec!["store", "files", path_arg(&missing)],
        vec!["store", "sweep", path_arg(&missing)],
        vec!["verify", path_arg(&missing)],
    ] {
        let out = persia(&args);
        // Not a corruption: the generic failure status (ROADMAP 6.6.7).
        assert_eq!(out.status.code(), Some(1), "{args:?}");
        assert!(!String::from_utf8_lossy(&out.stderr).is_empty(), "{args:?}");
        assert!(!missing.exists(), "{args:?} created {}", missing.display());
    }
}

#[test]
fn store_sweep_removes_stale_temporaries() {
    let _serial = serial();
    let dir = tempfile::tempdir().unwrap();
    let root = std::fs::canonicalize(dir.path()).unwrap();
    std::fs::create_dir(root.join("segments@")).unwrap();
    let stale = [
        "@tmp.0123456789abcdef.0",
        "segments@/@tmp.fedcba9876543210.7",
    ];
    for s in stale {
        std::fs::write(root.join(s), b"crashed put").unwrap();
    }
    std::fs::write(root.join("segments@/1.seg"), b"an object").unwrap();

    let found = lines(&persia(&["store", "files", path_arg(&root)]));
    assert_eq!(found.len(), 2, "{found:?}");
    assert!(
        found
            .iter()
            .all(|(a, k, ..)| a == "found" && k == "temporary")
    );
    let swept = lines(&persia(&["store", "sweep", path_arg(&root)]));
    if cfg!(unix) {
        assert_eq!(
            swept,
            [
                row("removed", "temporary", "free", "@tmp.0123456789abcdef.0"),
                row("removed", "temporary", "free", "@tmp.fedcba9876543210.7"),
            ]
        );
        for s in stale {
            assert!(!root.join(s).exists(), "{s}");
        }
    } else {
        // Windows: unknown whether in use, so only --force removes them.
        assert!(
            swept
                .iter()
                .all(|(a, _, s, _)| a == "kept" && s == "unknown")
        );
        let forced = lines(&persia(&["store", "sweep", "--force", path_arg(&root)]));
        assert_eq!(forced.len(), stale.len(), "{forced:?}");
        assert!(forced.iter().all(|(a, ..)| a == "removed"), "{forced:?}");
        for s in stale {
            assert!(!root.join(s).exists(), "{s}");
        }
    }
    assert!(root.join("segments@/1.seg").exists());
}

/// A quarantine copy the sweep's own open makes (of a corrupt tail) is never removed by that sweep: nobody has seen
/// it yet (ADR-0014). The copies that existed before are.
#[test]
fn container_sweep_keeps_a_quarantine_copy_its_own_open_made() {
    let _serial = serial();
    let (_dir, path) = container();
    // Bytes after the last frame that are neither zeros nor frames: a read-write open quarantines them.
    let mut bytes = std::fs::read(&path).unwrap();
    bytes.extend_from_slice(&[0xab; 100]);
    std::fs::write(&path, &bytes).unwrap();

    let out = persia(&["container", "sweep", "--quarantine", path_arg(&path)]);
    let got = lines(&out);
    assert!(
        got.contains(&row("removed", "quarantine", "free", QUARANTINE)),
        "{got:?}"
    );
    let new: Vec<_> = got
        .iter()
        .filter(|(a, k, _, n)| a == "kept" && k == "quarantine" && n != QUARANTINE)
        .collect();
    assert_eq!(new.len(), 1, "{got:?}");
    assert!(path.with_file_name(&new[0].3).exists());
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("kept for inspection"), "{err}");
    // A second sweep removes it: by now it was listed.
    let again = lines(&persia(&[
        "container",
        "sweep",
        "--quarantine",
        path_arg(&path),
    ]));
    assert_eq!(again, [row("removed", "quarantine", "free", &new[0].3)]);
}

/// A relative path works like the absolute one: the removed files are matched against the listing whichever way
/// the container was named.
#[test]
fn container_sweep_with_a_relative_path() {
    let _serial = serial();
    let (dir, path) = container();
    let out = Command::new(env!("CARGO_BIN_EXE_persia"))
        .args(["container", "sweep", "--quarantine", "app.persia"])
        .current_dir(dir.path())
        .output()
        .unwrap();
    assert_eq!(
        lines(&out),
        [
            row("removed", "quarantine", "free", QUARANTINE),
            row("removed", "temporary", "free", TMP),
        ]
    );
    assert!(!path.with_file_name(TMP).exists());
}

/// A path with control characters stays one line of four fields: they are escaped.
#[cfg(unix)]
#[test]
fn control_characters_in_paths_are_escaped() {
    let _serial = serial();
    let dir = tempfile::tempdir().unwrap();
    let odd = std::fs::canonicalize(dir.path()).unwrap().join("a\tb\nc");
    std::fs::create_dir(&odd).unwrap();
    let path = odd.join("app.persia");
    drop(Container::create(&path).unwrap());
    std::fs::write(odd.join(TMP), b"half a container").unwrap();
    let out = persia(&["container", "files", path_arg(&path)]);
    assert!(out.status.success());
    let text = String::from_utf8(out.stdout).unwrap();
    let rows: Vec<&str> = text.lines().collect();
    assert_eq!(rows.len(), 1, "{text:?}");
    let fields: Vec<&str> = rows[0].split('\t').collect();
    assert_eq!(fields.len(), 4, "{text:?}");
    assert!(fields[3].contains(r"a\tb\nc"), "{text:?}");
}

/// A sweep that fails part-way prints what it removed before failing, then the error: here the root's stale file
/// goes first, and a read-only directory then makes the sweep fail.
#[cfg(unix)]
#[test]
fn a_failed_store_sweep_still_reports_what_it_removed() {
    use std::os::unix::fs::PermissionsExt;
    let _serial = serial();
    let dir = tempfile::tempdir().unwrap();
    let root = std::fs::canonicalize(dir.path()).unwrap();
    let first = root.join("@tmp.0123456789abcdef.0");
    std::fs::write(&first, b"crashed put").unwrap();
    let locked = root.join("b@");
    std::fs::create_dir(&locked).unwrap();
    std::fs::write(locked.join("@tmp.0123456789abcdef.1"), b"crashed put").unwrap();
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o555)).unwrap();
    let out = persia(&["store", "sweep", path_arg(&root)]);
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o755)).unwrap();
    if locked.join("@tmp.0123456789abcdef.1").exists() {
        // Not running as root, which could remove it anyway.
        assert!(!out.status.success());
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert_eq!(
            stdout.lines().collect::<Vec<_>>(),
            [format!("removed\ttemporary\tfree\t{}", first.display())],
            "{stdout}"
        );
        assert!(!String::from_utf8_lossy(&out.stderr).is_empty());
    } else {
        // Root removes files in a read-only directory: the sweep succeeds and removes both.
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(String::from_utf8_lossy(&out.stdout).lines().count(), 2);
    }
    assert!(!first.exists());
}

/// A database with one committed document, one synced but uncommitted, and its writer, still open.
fn database(path: &Path) -> persia_engine::db::Database {
    use persia_engine::db::{Database, DatabaseOptions};
    use persia_engine::document::{Document, Value};
    use persia_engine::schema::{FieldKind, SchemaBuilder, TextOptions};
    use persia_engine::wal::Durability;

    let schema = SchemaBuilder::new("notes")
        .field("body", FieldKind::Text(TextOptions::default()))
        .build()
        .unwrap();
    let body = schema.field("body").unwrap().id();
    let mut db = Database::create(path, DatabaseOptions::default()).unwrap();
    db.create_collection(schema).unwrap();
    for (id, durability) in [("n1", Durability::Fsync), ("n2", Durability::Fsync)] {
        let doc = Document::new(id).with(body, Value::String(format!("note {id}")));
        db.put("notes", &doc, durability).unwrap();
        if id == "n1" {
            db.commit().unwrap();
        }
    }
    db
}

/// `key value` pairs of `persia verify`'s output, which must have succeeded.
fn report(out: &Output) -> Vec<(String, String)> {
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout.clone())
        .unwrap()
        .lines()
        .map(|l| {
            let (key, value) = l.split_once(' ').unwrap();
            (key.to_owned(), value.trim_start().to_owned())
        })
        .collect()
}

fn pair(key: &str, value: &str) -> (String, String) {
    (key.into(), value.into())
}

#[test]
fn verify_reports_a_sound_database_also_beside_its_writer() {
    let _serial = serial();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");
    let writer = database(&path);
    let expected = [
        pair("seq", "3"),
        pair("collections", "1"),
        pair("segments", "1"),
        pair("documents", "1 (0 deleted)"),
        pair("replayed", "1 WAL records"),
        pair("uncommitted", "1 frames"),
        pair("tail", "clean"),
        pair("analysis", "every text field"),
        pair("references", "0 to 0 blobs"),
        pair("pack", "none"),
        pair("scan", "no pack"),
        pair(
            "rehashed",
            "skipped (--deep re-hashes every referenced blob)",
        ),
        pair("verify", "ok"),
    ];
    // Read-only: the writer keeps its lock and the file is unchanged.
    let before = std::fs::read(&path).unwrap();
    assert_eq!(report(&persia(&["verify", path_arg(&path)])), expected);
    assert_eq!(std::fs::read(&path).unwrap(), before);
    drop(writer);
    assert_eq!(report(&persia(&["verify", path_arg(&path)])), expected);
}

/// ROADMAP 6.6.8: a schema naming a registered analyzer, which this command cannot load. `verify` replays and checks
/// every record without analyzing that field, names it in the `analysis` row, and succeeds (a skip is not a failure).
#[test]
fn verify_skips_and_names_a_field_whose_registered_analyzer_it_lacks() {
    use persia_engine::analysis::{Analyzer, AnalyzerRegistry, WhitespaceTokenizer};
    use persia_engine::db::{Database, DatabaseOptions};
    use persia_engine::document::{Document, Value};
    use persia_engine::schema::CollectionSchema;
    use persia_engine::wal::Durability;

    let _serial = serial();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");
    let mut registry = AnalyzerRegistry::builtin();
    registry
        .register("tags", 1, Analyzer::builder(WhitespaceTokenizer).build())
        .unwrap();
    let schema = CollectionSchema::from_json_in(
        r#"{"name": "notes", "fields": {"tags": {"type": "text", "analyzer": "tags"}, "body": {"type": "text"}}}"#,
        &registry,
    )
    .unwrap();
    let tags = schema.field("tags").unwrap().id();
    let options = DatabaseOptions {
        registry,
        ..DatabaseOptions::default()
    };
    let mut db = Database::create(&path, options).unwrap();
    db.create_collection(schema).unwrap();
    for id in ["n1", "n2"] {
        let doc = Document::new(id).with(tags, Value::String("a b".into()));
        db.put("notes", &doc, Durability::Fsync).unwrap();
        if id == "n1" {
            db.commit().unwrap();
        }
    }
    drop(db);
    let found = report(&persia(&["verify", path_arg(&path)]));
    for expected in [
        pair("documents", "1 (0 deleted)"),
        pair("replayed", "1 WAL records"),
        pair(
            "analysis",
            "skipped for notes.tags (tags@1) (not registered with this build; their WAL records are validated, not \
             analyzed)",
        ),
        pair("verify", "ok"),
    ] {
        assert!(found.contains(&expected), "{expected:?} in {found:?}");
    }
}

#[test]
fn verify_reports_a_torn_tail_and_fails_on_a_corrupt_one() {
    let _serial = serial();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");
    drop(database(&path));
    let mut bytes = std::fs::read(&path).unwrap();
    let end = bytes.len();
    bytes.resize(end + 4096, 0);
    std::fs::write(&path, &bytes).unwrap();
    let found = report(&persia(&["verify", path_arg(&path)]));
    let tail = format!("torn at offset {end} (a read-write open truncates it)");
    assert!(found.contains(&pair("tail", &tail)), "{found:?}");

    bytes[end + 100] = 0x5a;
    std::fs::write(&path, &bytes).unwrap();
    let out = persia(&["verify", path_arg(&path)]);
    // Corruption has its own exit status (ROADMAP 6.6.7).
    assert_eq!(out.status.code(), Some(3));
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("corrupt after its last commit"), "{err}");
    assert_eq!(out.stdout, b"");
}

/// Every command that opens a file that is not a container says so once (ROADMAP 10.5.58): the engine's `container`
/// error (`DatabaseError::Container`) leaves the format's `bad magic` to `source()`, and the CLI prints each cause
/// once. Before, `stats`, `dump documents`, `compact` and `gc` printed it twice. The status stays 4.
#[test]
fn a_file_that_is_not_a_container_is_named_once() {
    let _serial = serial();
    let dir = tempfile::tempdir().unwrap();
    let notes = dir.path().join("notes.txt");
    std::fs::write(&notes, b"this is not a database").unwrap();
    let input = dir.path().join("in.jsonl");
    std::fs::write(&input, "{\"id\": \"1\", \"title\": \"x\"}\n").unwrap();
    let (file, input) = (path_arg(&notes), path_arg(&input));
    for args in [
        vec!["stats", file],
        vec!["verify", file],
        vec!["search", file, "--collection", "c", "--query", "x"],
        vec![
            "search",
            file,
            "--collection",
            "c",
            "--query",
            "x",
            "--json",
        ],
        vec!["dump", "documents", file, "--collection", "c"],
        vec!["import", file, "--collection", "c", "--input", input],
        vec!["compact", file],
        vec!["gc", file],
        vec!["inspect", "container", file],
        vec!["container", "sweep", file],
    ] {
        let out = persia(&args);
        let stderr = String::from_utf8(out.stderr).unwrap();
        assert_eq!(out.status.code(), Some(4), "{args:?}: {stderr}");
        assert_eq!(out.stdout, b"", "{args:?}");
        assert_eq!(
            stderr.matches("bad magic: not a Persia container").count(),
            1,
            "{args:?}: {stderr}"
        );
    }
    assert_eq!(std::fs::read(&notes).unwrap(), b"this is not a database");
}

#[test]
fn a_file_that_is_not_a_container_exits_with_4() {
    let _serial = serial();
    let dir = tempfile::tempdir().unwrap();
    let notes = dir.path().join("notes.txt");
    std::fs::write(&notes, b"this is not a database").unwrap();
    let empty = dir.path().join("empty");
    std::fs::write(&empty, b"").unwrap();
    for path in [&notes, &empty] {
        for args in [
            vec!["verify", path_arg(path)],
            vec!["container", "sweep", path_arg(path)],
        ] {
            let out = persia(&args);
            assert_eq!(
                out.status.code(),
                Some(4),
                "{args:?}: {}",
                String::from_utf8_lossy(&out.stderr)
            );
        }
    }

    // The magic is intact and the header CRC is not: a damaged container, still 3.
    let db = dir.path().join("app.persia");
    drop(Container::create(&db).unwrap());
    let mut bytes = std::fs::read(&db).unwrap();
    bytes[12] ^= 0xff;
    std::fs::write(&db, &bytes).unwrap();
    let out = persia(&["verify", path_arg(&db)]);
    assert_eq!(
        out.status.code(),
        Some(3),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let help = persia(&["verify", "--help"]);
    let text = String::from_utf8(help.stdout).unwrap();
    assert!(
        help.status.success() && text.contains("4 when the file is not a Persia container"),
        "{text}\n{}",
        String::from_utf8_lossy(&help.stderr)
    );
    let root = String::from_utf8(persia(&["--help"]).stdout).unwrap();
    assert!(
        root.contains("4 the file is not a Persia container"),
        "{root}"
    );
}

#[test]
fn verify_usage_errors_exit_with_2() {
    let _serial = serial();
    let out = persia(&["verify"]);
    assert_eq!(out.status.code(), Some(2));
}

/// One frame row of `persia inspect container`: `(offset, len, frame_seq, kind, state, note)`.
type FrameRow = (u64, u64, u64, String, String, String);

/// What [`inspected`] splits the output into.
type Inspected = (Vec<(String, String)>, Vec<FrameRow>, Vec<Vec<String>>);

/// The output of `persia inspect container`, which must have succeeded: its `key value` lines, its frame rows, and
/// the record rows after `records of id` (`frame record state op collection`, each split on whitespace).
fn inspected(out: &Output) -> Inspected {
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let text = String::from_utf8(out.stdout.clone()).unwrap();
    let mut sections = text.split("\n\n");
    let keys = sections
        .next()
        .unwrap()
        .lines()
        .map(|l| {
            let (key, value) = l.split_once(' ').unwrap();
            (key.to_owned(), value.trim_start().to_owned())
        })
        .collect();
    let frames = sections
        .next()
        .unwrap()
        .lines()
        .skip(1)
        .map(|l| {
            let f: Vec<&str> = l.split_whitespace().collect();
            let n = |i: usize| f[i].parse::<u64>().unwrap();
            (n(0), n(1), n(2), f[3].into(), f[4].into(), f[5..].join(" "))
        })
        .collect();
    let records = sections.next().map_or_default(|s| {
        s.lines()
            .skip(2)
            .map(|l| l.split_whitespace().map(str::to_owned).collect())
            .collect()
    });
    (keys, frames, records)
}

/// ROADMAP 6.6.10: the superblock, every frame from `wal_start` with its state (a stray Manifest after `log_end`, as
/// a commit cut before its slot write leaves, with its `seq`), and by id the WAL records not yet flushed, beside a
/// live writer and without changing the file.
#[test]
fn inspect_container_lists_frames_and_the_records_of_an_id() {
    use persia_engine::wal::Durability;
    use persia_format::block::Compression;
    use persia_format::frame::FrameKind;

    let _serial = serial();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");
    let mut writer = database(&path);
    // n1 is in a segment (its put was flushed); its delete, synced, is not.
    writer.delete("notes", "n1", Durability::Fsync).unwrap();
    drop(writer);
    // A copy of the committed manifest after `log_end`: a cut commit's frame. The writer holding the lock stays open
    // through every inspection below.
    let (_writer, committed_seq) = {
        let mut c = Container::open(&path, Mode::ReadWrite).unwrap();
        let sb = *c.superblock();
        let manifest = c.read_frame(sb.manifest_off, 1 << 20).unwrap().payload;
        c.append(FrameKind::Manifest, &manifest, Compression::None)
            .unwrap();
        c.sync().unwrap();
        (c, sb.seq)
    };

    let c = Container::open(&path, Mode::ReadOnly).unwrap();
    let sb = *c.superblock();
    let before = std::fs::read(&path).unwrap();
    let (keys, frames, records) = inspected(&persia(&[
        "inspect",
        "container",
        path_arg(&path),
        "--id",
        "n1",
    ]));
    assert_eq!(std::fs::read(&path).unwrap(), before, "read-only");
    for (key, value) in [
        ("seq", sb.seq.to_string()),
        ("wal_start", sb.wal_start.to_string()),
        ("log_end", sb.log_end.to_string()),
        ("tail", format!("clean at {}", c.end())),
    ] {
        assert!(keys.contains(&pair(key, &value)), "{key}: {keys:?}");
    }
    let want: Vec<(u64, u64, u64, String)> = c
        .frames()
        .iter()
        .map(|f| (f.offset, f.len, f.frame_seq, format!("{:?}", f.kind)))
        .collect();
    let kind = |k: &str| match k {
        "wal" => "WalChunk",
        "manifest" => "Manifest",
        "segment" => "Segment",
        "tombstones" => "TombstoneSidecar",
        other => panic!("{other}"),
    };
    let got: Vec<(u64, u64, u64, String)> = frames
        .iter()
        .map(|(o, l, s, k, ..)| (*o, *l, *s, kind(k).to_owned()))
        .collect();
    assert_eq!(got, want);
    for (offset, _, _, kind, state, _) in &frames {
        let after = if *offset >= sb.log_end {
            "uncommitted"
        } else {
            "committed"
        };
        assert_eq!(state, after, "{offset} {kind}");
    }
    let manifests: Vec<(&str, &str)> = frames
        .iter()
        .filter(|f| f.3 == "manifest")
        .map(|f| (f.4.as_str(), f.5.as_str()))
        .collect();
    let seq = committed_seq.to_string();
    assert_eq!(
        manifests,
        [
            ("committed", format!("seq {seq}, the slot's").as_str()),
            ("uncommitted", format!("seq {seq}").as_str()),
        ]
    );
    // The delete of n1, logged after the commit: one record, after `log_end`.
    assert_eq!(records.len(), 1, "{records:?}");
    assert_eq!(records[0][2..], ["uncommitted", "delete", "\"notes\""]);
    // n2's put, by its encoded id.
    let (_, _, n2) = inspected(&persia(&[
        "inspect",
        "container",
        path_arg(&path),
        "--id",
        "n2",
    ]));
    assert_eq!(n2.len(), 1, "{n2:?}");
    assert_eq!(n2[0][2..], ["uncommitted", "put", "\"notes\""]);
    let (_, _, none) = inspected(&persia(&[
        "inspect",
        "container",
        path_arg(&path),
        "--id",
        "zz",
    ]));
    assert!(none.is_empty(), "{none:?}");

    // Not a container: exit 4, like verify.
    let other = dir.path().join("other");
    std::fs::write(&other, b"not a persia file at all").unwrap();
    assert_eq!(
        persia(&["inspect", "container", path_arg(&other)])
            .status
            .code(),
        Some(4)
    );
}

/// Runs `persia inspect container <path> [--id id]` and checks the file is unchanged by it (read-only, ROADMAP
/// 6.6.10).
fn inspect_container(path: &Path, id: Option<&str>) -> Output {
    let before = std::fs::read(path).unwrap();
    let mut args = vec!["inspect", "container", path_arg(path)];
    if let Some(id) = id {
        args.extend(["--id", id]);
    }
    let out = persia(&args);
    assert_eq!(
        std::fs::read(path).unwrap(),
        before,
        "inspection is read-only"
    );
    out
}

/// The frame rows' `(offset, len, frame_seq)` must be exactly the container's frames, in order.
fn assert_rows_are_the_frames(path: &Path, frames: &[FrameRow]) {
    let c = Container::open(path, Mode::ReadOnly).unwrap();
    let want: Vec<(u64, u64, u64)> = c
        .frames()
        .iter()
        .map(|f| (f.offset, f.len, f.frame_seq))
        .collect();
    let got: Vec<(u64, u64, u64)> = frames.iter().map(|f| (f.0, f.1, f.2)).collect();
    assert_eq!(got, want);
}

/// Appends a frame of `kind` holding `payload` after `log_end` and syncs it: its frame CRC holds, so the container
/// accepts it, whatever the payload means. Returns its offset.
fn append_raw(path: &Path, kind: persia_format::frame::FrameKind, payload: &[u8]) -> u64 {
    use persia_format::block::Compression;
    let mut c = Container::open(path, Mode::ReadWrite).unwrap();
    let offset = c.end();
    c.append(kind, payload, Compression::None).unwrap();
    c.sync().unwrap();
    offset
}

/// A WAL chunk frame whose payload is not a WAL chunk is one `unreadable:` record row; the records of the other
/// chunks are still listed, and the command succeeds (`persia verify` is the check that fails on it).
#[test]
fn inspect_container_reports_an_undecodable_wal_chunk_and_lists_the_rest() {
    use persia_format::frame::FrameKind;

    let _serial = serial();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");
    drop(database(&path));
    // n2's chunk, the last WAL frame; then the garbage chunk, then a copy of n2's chunk after it, so a listing
    // that stopped at the garbage would miss a record.
    let n2_chunk = {
        let c = Container::open(&path, Mode::ReadOnly).unwrap();
        let f = c
            .frames()
            .iter()
            .rfind(|f| f.kind == FrameKind::WalChunk)
            .copied()
            .unwrap();
        (f.offset, c.read_frame(f.offset, 1 << 20).unwrap().payload)
    };
    let bad = append_raw(&path, FrameKind::WalChunk, b"garbage");
    let copy = append_raw(&path, FrameKind::WalChunk, &n2_chunk.1);

    let out = inspect_container(&path, Some("n2"));
    let (_, frames, records) = inspected(&out);
    assert_rows_are_the_frames(&path, &frames);
    let row = frames.iter().find(|f| f.0 == bad).unwrap();
    assert_eq!((row.3.as_str(), row.4.as_str()), ("wal", "uncommitted"));
    // In log order: n2's put, the garbage chunk as one row, n2's put again from the copy.
    let summary: Vec<(String, String)> = records
        .iter()
        .map(|r| (r[0].clone(), r[3].clone()))
        .collect();
    assert_eq!(
        summary,
        [
            (n2_chunk.0.to_string(), "put".to_owned()),
            (bad.to_string(), "unreadable:".to_owned()),
            (copy.to_string(), "put".to_owned()),
        ],
        "{records:?}"
    );
    assert_eq!(records[0][2..], ["uncommitted", "put", "\"notes\""]);
    assert_eq!(records[1][1..3], ["-", "uncommitted"]);
    assert_eq!(records[2][2..], ["uncommitted", "put", "\"notes\""]);
    // Without --id no record is decoded, so nothing is reported unreadable.
    let (_, frames, records) = inspected(&inspect_container(&path, None));
    assert_rows_are_the_frames(&path, &frames);
    assert!(records.is_empty(), "{records:?}");
}

/// A Manifest frame whose payload does not decode says so on its row; the other rows are unaffected. A manifest of an
/// encoding version this build does not read is unreadable too, although its `seq` field is there: only a manifest
/// that decodes, or one refused for an analyzer the build lacks, gets a `seq` on its row (ROADMAP 10.5.59).
#[test]
fn inspect_container_reports_an_undecodable_manifest() {
    use persia_format::checksum::crc32c;
    use persia_format::frame::FrameKind;

    let _serial = serial();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");
    drop(database(&path));
    let bad = append_raw(&path, FrameKind::Manifest, b"not a manifest");
    // SPEC §8.7: the magic, version 2, seq 77, fence_token, wal_start, no collections, then the CRC-32C.
    let mut newer = b"PMNF".to_vec();
    newer.extend_from_slice(&2u32.to_le_bytes());
    newer.extend_from_slice(&77u64.to_le_bytes());
    newer.extend_from_slice(&[0; 20]);
    let crc = crc32c(&newer);
    newer.extend_from_slice(&crc.to_le_bytes());
    let newer_at = append_raw(&path, FrameKind::Manifest, &newer);

    let (_, frames, _) = inspected(&inspect_container(&path, Some("n1")));
    assert_rows_are_the_frames(&path, &frames);
    let manifests: Vec<(u64, &str, &str)> = frames
        .iter()
        .filter(|f| f.3 == "manifest")
        .map(|f| (f.0, f.4.as_str(), f.5.as_str()))
        .collect();
    assert_eq!(manifests.len(), 3, "{manifests:?}");
    assert!(
        manifests[0].1 == "committed" && manifests[0].2.ends_with(", the slot's"),
        "{manifests:?}"
    );
    assert!(manifests[0].2.starts_with("seq "), "{manifests:?}");
    assert_eq!((manifests[1].0, manifests[1].1), (bad, "uncommitted"));
    assert!(manifests[1].2.starts_with("unreadable: "), "{manifests:?}");
    assert_eq!((manifests[2].0, manifests[2].1), (newer_at, "uncommitted"));
    assert_eq!(
        manifests[2].2,
        "unreadable: manifest encoding version 2 (this build reads 1)"
    );
}

/// A torn tail (zeros after the last frame, as a crash mid-append leaves) is reported on the `tail` line, the
/// valid frames before it are listed, and the command succeeds without truncating anything.
#[test]
fn inspect_container_reports_a_torn_tail() {
    let _serial = serial();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");
    drop(database(&path));
    let mut bytes = std::fs::read(&path).unwrap();
    let end = bytes.len();
    bytes.resize(end + 4096, 0);
    std::fs::write(&path, &bytes).unwrap();

    let out = inspect_container(&path, Some("n2"));
    assert_eq!(out.status.code(), Some(0));
    let (keys, frames, records) = inspected(&out);
    let tail = &keys.iter().find(|(k, _)| k == "tail").unwrap().1;
    assert!(tail.starts_with(&format!("torn at {end}")), "{tail}");
    assert!(keys.contains(&pair("end", &end.to_string())), "{keys:?}");
    assert_rows_are_the_frames(&path, &frames);
    assert!(frames.iter().all(|f| f.0 < end as u64), "{frames:?}");
    assert_eq!(records.len(), 1, "{records:?}");
    assert_eq!(records[0][3], "put");
}

/// A database just created, with nothing put: its frames (the first commit's) are listed and committed, the
/// manifest is the slot's, and an id has no records.
#[test]
fn inspect_container_lists_a_fresh_database() {
    use persia_engine::db::{Database, DatabaseOptions};

    let _serial = serial();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");
    drop(Database::create(&path, DatabaseOptions::default()).unwrap());

    let (keys, frames, records) = inspected(&inspect_container(&path, Some("x")));
    let c = Container::open(&path, Mode::ReadOnly).unwrap();
    assert!(
        keys.contains(&pair("tail", &format!("clean at {}", c.end()))),
        "{keys:?}"
    );
    assert_ne!(frames.len(), 0);
    assert_rows_are_the_frames(&path, &frames);
    assert!(frames.iter().all(|f| f.4 == "committed"), "{frames:?}");
    let manifests: Vec<&str> = frames
        .iter()
        .filter(|f| f.3 == "manifest")
        .map(|f| f.5.as_str())
        .collect();
    assert_eq!(manifests.len(), 1, "{frames:?}");
    assert!(manifests[0].ends_with(", the slot's"), "{manifests:?}");
    assert!(records.is_empty(), "{records:?}");
}

/// Damage that is not a torn tail (a corrupt frame after the last commit) never makes inspection panic or fail: it
/// lists the frames before it with a `corrupt at` tail, exits 0, and leaves the file as it was.
#[test]
fn inspect_container_on_a_corrupt_tail_does_not_panic() {
    let _serial = serial();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");
    drop(database(&path));
    let mut bytes = std::fs::read(&path).unwrap();
    let end = bytes.len();
    bytes.resize(end + 4096, 0);
    bytes[end + 100] = 0x5a;
    std::fs::write(&path, &bytes).unwrap();

    let out = inspect_container(&path, Some("n2"));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(!stderr.contains("panicked"), "{stderr}");
    assert_eq!(out.status.code(), Some(0), "{stderr}");
    let (keys, frames, _) = inspected(&out);
    let tail = &keys.iter().find(|(k, _)| k == "tail").unwrap().1;
    assert!(tail.starts_with(&format!("corrupt at {end}")), "{tail}");
    assert!(frames.iter().all(|f| f.0 < end as u64), "{frames:?}");
}

/// A put whose document id cannot be read may be the record sought: `--id` lists it, whatever the id, as an
/// `unreadable id` row, and goes on with the next record.
#[test]
fn inspect_container_lists_a_put_whose_id_cannot_be_read() {
    use persia_engine::wal::{WalRecord, encode_chunk};
    use persia_format::frame::FrameKind;

    let _serial = serial();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");
    drop(database(&path));
    let chunk = encode_chunk(&[
        WalRecord::put("notes", b"\xff not a document").unwrap(),
        WalRecord::delete("notes", "n9").unwrap(),
    ])
    .unwrap();
    let at = append_raw(&path, FrameKind::WalChunk, &chunk);
    let (_, _, records) = inspected(&inspect_container(&path, Some("n9")));
    let rows: Vec<&[String]> = records.iter().map(|r| &r[..5]).collect();
    let at = at.to_string();
    assert_eq!(
        rows,
        [
            &[
                at.clone(),
                "0".into(),
                "uncommitted".into(),
                "put".into(),
                "\"notes\"".into()
            ][..],
            &[
                at,
                "1".into(),
                "uncommitted".into(),
                "delete".into(),
                "\"notes\"".into()
            ][..],
        ],
        "{records:?}"
    );
    assert_eq!(records[0][5], "unreadable");
}

/// A WAL chunk whose header decodes but whose second record is damaged (its CRC fails): the first record is listed,
/// the damaged one is an `unreadable:` row, the rest of that chunk is not read (the records cannot be delimited past
/// it), and the next chunk is listed again.
#[test]
fn inspect_container_reports_a_damaged_record_inside_a_chunk() {
    use persia_engine::wal::{WalRecord, encode_chunk};
    use persia_format::frame::FrameKind;

    let _serial = serial();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");
    drop(database(&path));
    let records = [
        WalRecord::delete("notes", "n9").unwrap(),
        WalRecord::delete("notes", "n9").unwrap(),
        WalRecord::delete("notes", "n9").unwrap(),
    ];
    let mut chunk = encode_chunk(&records).unwrap();
    let whole = encode_chunk(&records[..1]).unwrap();
    // The first byte of the second record's id: its body changes, its CRC no longer holds.
    let second = whole.len() + 4 + 2 + "notes".len();
    chunk[second] ^= 0x01;
    let damaged = append_raw(&path, FrameKind::WalChunk, &chunk);
    let after = append_raw(
        &path,
        FrameKind::WalChunk,
        &encode_chunk(&records[..1]).unwrap(),
    );

    let (_, _, rows) = inspected(&inspect_container(&path, Some("n9")));
    let summary: Vec<(String, String, String)> = rows
        .iter()
        .map(|r| (r[0].clone(), r[1].clone(), r[3].clone()))
        .collect();
    let (damaged, after) = (damaged.to_string(), after.to_string());
    assert_eq!(
        summary,
        [
            (damaged.clone(), "0".to_owned(), "delete".to_owned()),
            (damaged, "-".to_owned(), "unreadable:".to_owned()),
            (after, "0".to_owned(), "delete".to_owned()),
        ],
        "{rows:?}"
    );
}

/// A WAL frame the container accepts but cannot hand over (its zstd payload inflates past the largest chunk, SPEC
/// §8.2) is one `unreadable:` row; the command goes on and succeeds. Small on disk: 64 MiB of zeros compress to a few
/// KiB.
#[test]
fn inspect_container_reports_a_wal_frame_it_cannot_read() {
    use persia_engine::wal::{MAX_CHUNK_LEN, WalRecord, encode_chunk};
    use persia_format::block::Compression;
    use persia_format::frame::FrameKind;

    let _serial = serial();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");
    drop(database(&path));
    let big = {
        let mut c = Container::open(&path, Mode::ReadWrite).unwrap();
        let offset = c.end();
        let zeros = vec![0_u8; MAX_CHUNK_LEN + 1];
        c.append(FrameKind::WalChunk, &zeros, Compression::Zstd { level: 1 })
            .unwrap();
        c.sync().unwrap();
        offset
    };
    assert!(
        std::fs::metadata(&path).unwrap().len() < 1 << 20,
        "stays small"
    );
    let after = append_raw(
        &path,
        FrameKind::WalChunk,
        &encode_chunk(&[WalRecord::delete("notes", "n9").unwrap()]).unwrap(),
    );

    let (_, frames, rows) = inspected(&inspect_container(&path, Some("n9")));
    assert!(
        frames.iter().any(|f| f.0 == big && f.3 == "wal"),
        "{frames:?}"
    );
    let summary: Vec<(String, String)> =
        rows.iter().map(|r| (r[0].clone(), r[3].clone())).collect();
    assert_eq!(
        summary,
        [
            (big.to_string(), "unreadable:".to_owned()),
            (after.to_string(), "delete".to_owned()),
        ],
        "{rows:?}"
    );
}

/// A database whose collection `files` holds `a` with a stored blob, committed (in a segment), and `b` with another,
/// only in the WAL; its writer is dropped. Returns the two blob references.
fn blob_database(path: &Path) -> (persia_format::BlobRef, persia_format::BlobRef) {
    use persia::internal::documents::{Blob, BlobDatabase};
    use persia_engine::db::DatabaseOptions;
    use persia_engine::document::Document;
    use persia_engine::schema::SchemaBuilder;
    use persia_engine::wal::Durability;

    let mut db = BlobDatabase::create(path, DatabaseOptions::default()).unwrap();
    db.log_mut()
        .create_collection(SchemaBuilder::new("files").build().unwrap())
        .unwrap();
    let a = db
        .put(
            "files",
            &Document::new("a"),
            Blob::from_reader(&[1_u8; 3000][..]),
            Durability::Fsync,
        )
        .unwrap();
    db.commit().unwrap();
    let b = db
        .put(
            "files",
            &Document::new("b"),
            Blob::from_reader(&vec![2_u8; 70_000][..]),
            Durability::Fsync,
        )
        .unwrap();
    (a, b)
}

/// A reference set below the public API (`Document::set_blob_ref`), with no blob behind it, in a document `id`.
fn dangling(path: &Path, id: &str, commit: bool) -> persia_format::BlobId {
    use persia_engine::db::{Database, DatabaseOptions};
    use persia_engine::document::Document;
    use persia_engine::wal::Durability;
    use persia_format::{BlobId, BlobRef};

    let blob_id = BlobId::from_bytes([0x5a; 32]);
    let mut db = Database::open(path, DatabaseOptions::default()).unwrap();
    let mut doc = Document::new(id);
    doc.set_blob_ref(Some(
        BlobRef::new(
            blob_id,
            3,
            "text/plain",
            1 << 16,
            std::collections::BTreeMap::new(),
        )
        .unwrap(),
    ));
    db.put("files", &doc, Durability::Fsync).unwrap();
    if commit {
        db.commit().unwrap();
    }
    blob_id
}

#[test]
fn verify_checks_every_referenced_blob_and_scans_the_pack() {
    let _serial = serial();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");
    blob_database(&path);
    let found = report(&persia(&["verify", path_arg(&path)]));
    for row in [
        pair("references", "2 to 2 blobs"),
        pair("pack", "2 blobs bound"),
        // Each blob is one chunk at the default chunk size (4 MiB), then its index frame.
        pair("scan", "4 frames: 2 chunks (0 orphans), 2 indexes"),
        pair(
            "rehashed",
            "skipped (--deep re-hashes every referenced blob)",
        ),
    ] {
        assert!(found.contains(&row), "{found:?}");
    }
    let quick = report(&persia(&["verify", "--quick", path_arg(&path)]));
    assert!(
        quick.contains(&pair("scan", "skipped (--quick)")),
        "{quick:?}"
    );
    let deep = report(&persia(&["verify", "--deep", path_arg(&path)]));
    assert!(deep.contains(&pair("rehashed", "2 blobs")), "{deep:?}");
    // The two cannot be asked for together.
    let both = persia(&["verify", "--quick", "--deep", path_arg(&path)]);
    assert_eq!(both.status.code(), Some(2));
}

/// The failure of a `persia verify` that must exit with the corruption status: its stderr.
fn corrupt(args: &[&str]) -> String {
    let out = persia(args);
    let err = String::from_utf8_lossy(&out.stderr).into_owned();
    assert_eq!(out.status.code(), Some(3), "{args:?}: {err}");
    assert_eq!(out.stdout, b"", "{args:?}");
    err
}

#[test]
fn verify_fails_on_a_dangling_reference_in_a_segment_or_the_wal() {
    let _serial = serial();
    for commit in [true, false] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("app.persia");
        blob_database(&path);
        let id = if commit { "in-segment" } else { "in-wal" };
        let blob_id = dangling(&path, id, commit);
        for mode in ["--quick", "--deep"] {
            let err = corrupt(&["verify", mode, path_arg(&path)]);
            for named in ["\"files\"", &format!("\"{id}\""), &blob_id.to_string()] {
                assert!(err.contains(named), "{mode}: {named} in {err}");
            }
            let place = if commit { "in segment" } else { "WAL record" };
            assert!(err.contains(place), "{mode}: {err}");
        }
    }
}

#[test]
fn verify_fails_on_a_container_copied_without_its_pack() {
    let _serial = serial();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");
    let (a, _) = blob_database(&path);
    let copy = dir.path().join("copy.persia");
    std::fs::copy(&path, &copy).unwrap();
    let err = corrupt(&["verify", "--quick", path_arg(&copy)]);
    assert!(err.contains("no blob pack"), "{err}");
    assert!(err.contains(&a.blob_id().to_string()), "{err}");
    // A database whose documents reference no blob needs no pack.
    let empty = dir.path().join("empty.persia");
    drop(database(&empty));
    report(&persia(&["verify", path_arg(&empty)]));
}

#[test]
fn verify_scans_every_pack_frame_unless_quick() {
    let _serial = serial();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");
    blob_database(&path);
    let pack = dir.path().join("app.persia.blobs");
    let mut bytes = std::fs::read(&pack).unwrap();
    // A byte of the first chunk's data (12288: the first frame; 24 + 32: its frame header and chunk head).
    bytes[12288 + 24 + 32 + 100] ^= 0x01;
    std::fs::write(&pack, &bytes).unwrap();
    let err = corrupt(&["verify", path_arg(&path)]);
    assert!(err.contains("scanning the blob pack"), "{err}");
    assert!(err.contains("12288"), "{err}");
    // The references are all bound: only the scan reads chunk bytes.
    report(&persia(&["verify", "--quick", path_arg(&path)]));
}

/// One damaged byte in the committed frames of a small pack (SPEC §9.5, ROADMAP 9.5.3): `persia verify` exits with the
/// corruption status (3), prints no report, and never panics, wherever the byte is (frame headers, chunk heads and
/// bytes, the index frame, padding, CRCs). A stride of offsets by default, every offset with `slow`; the in-process
/// test in `crates/persia/tests/verify.rs` checks every offset.
#[test]
fn verify_fails_with_the_corruption_status_on_any_damaged_pack_byte() {
    use persia::internal::documents::{Blob, BlobDatabase};
    use persia_engine::db::DatabaseOptions;
    use persia_engine::document::Document;
    use persia_engine::schema::SchemaBuilder;
    use persia_engine::wal::Durability;

    let _serial = serial();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");
    let mut db = BlobDatabase::create(&path, DatabaseOptions::default()).unwrap();
    db.log_mut()
        .create_collection(SchemaBuilder::new("files").build().unwrap())
        .unwrap();
    db.put(
        "files",
        &Document::new("a"),
        Blob::from_reader(&b"small"[..]),
        Durability::Fsync,
    )
    .unwrap();
    db.commit().unwrap();
    db.put(
        "files",
        &Document::new("b"),
        Blob::from_reader(&b"in the WAL"[..]),
        Durability::Fsync,
    )
    .unwrap();
    drop(db);
    let found = report(&persia(&["verify", path_arg(&path)]));
    assert!(
        found.contains(&pair("scan", "4 frames: 2 chunks (0 orphans), 2 indexes")),
        "{found:?}"
    );
    let pack = dir.path().join("app.persia.blobs");
    let bytes = std::fs::read(&pack).unwrap();
    // The committed frames end at `log_end`; nothing is staged after it here.
    let stride = if cfg!(feature = "slow") { 1 } else { 7 };
    let mut checked = 0;
    for at in (12288..bytes.len()).step_by(stride) {
        let mut damaged = bytes.clone();
        damaged[at] ^= 1 << (at % 8);
        std::fs::write(&pack, &damaged).unwrap();
        let out = persia(&["verify", path_arg(&path)]);
        let err = String::from_utf8_lossy(&out.stderr);
        assert_eq!(out.status.code(), Some(3), "byte {at}: {err}");
        assert_eq!(out.stdout, b"", "byte {at}");
        assert!(!err.contains("panicked"), "byte {at}: {err}");
        checked += 1;
    }
    assert!(checked > 20, "{checked}");
    std::fs::write(&pack, &bytes).unwrap();
    report(&persia(&["verify", path_arg(&path)]));
}

/// `persia --version` (and `-V`) prints `persia <version>`: the line the release workflow compares with the
/// release's version, run from each archive on a runner of its target (ROADMAP 10.5.3, `scripts/dist.sh`).
#[test]
fn version_prints_the_binary_name_and_the_package_version() {
    let _serial = serial();
    for flag in ["--version", "-V"] {
        let out = persia(&[flag]);
        assert_eq!(out.status.code(), Some(0), "{flag}");
        assert_eq!(
            String::from_utf8(out.stdout).unwrap(),
            format!("persia {}\n", env!("CARGO_PKG_VERSION")),
            "{flag}"
        );
        assert_eq!(out.stderr, b"", "{flag}");
    }
}

/// A cause that the error's own text lacks is still printed, once (ROADMAP 10.5.52, 10.5.58): the pack's open error
/// says `blob pack open failed` and leaves why to its `source()`. `persia search` and `persia import` print that
/// reason, which the `persia::Error`'s message holds since 10.5.58, and neither the message, the reason nor
/// `opening <path>` twice.
#[test]
fn a_cause_under_the_facade_that_its_message_lacks_is_printed_once() {
    let _serial = serial();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");
    let schema = dir.path().join("schema.json");
    let docs = dir.path().join("docs.jsonl");
    std::fs::write(
        &schema,
        r#"{"name": "n", "fields": {"t": {"type": "text"}}}"#,
    )
    .unwrap();
    std::fs::write(&docs, "{\"id\": \"1\", \"t\": \"lamp\"}\n").unwrap();
    let file = path_arg(&path);
    let args = [
        "--collection",
        "n",
        "--schema",
        path_arg(&schema),
        "--input",
        path_arg(&docs),
    ];
    let import = persia(&[&["import", file][..], &args].concat());
    assert!(import.status.success(), "{import:?}");
    // The pack's path is a directory: the pack does not open, and the reason is only the source's.
    let pack = dir.path().join("app.persia.blobs");
    std::fs::create_dir(&pack).unwrap();
    for command in [
        vec!["search", file, "--collection", "n", "--query", "lamp"],
        vec![
            "import",
            file,
            "--collection",
            "n",
            "--input",
            path_arg(&docs),
        ],
    ] {
        let out = persia(&command);
        let stderr = String::from_utf8(out.stderr).unwrap();
        assert_eq!(out.status.code(), Some(1), "{command:?}: {stderr}");
        // The reason is the operating system's (`Is a directory`) or the pack's (`... is not a regular file`), as
        // the platform and the open's mode give it: what is checked is that it is there, after the message, once.
        let prefix = format!("persia: opening {file}: blob pack open failed: ");
        let reason = stderr
            .strip_prefix(&prefix)
            .unwrap_or_else(|| panic!("{command:?}: {stderr}"));
        assert!(!reason.trim_end().is_empty(), "{command:?}: {stderr}");
        assert_eq!(
            stderr.matches("blob pack open failed").count(),
            1,
            "{command:?}: {stderr}"
        );
        assert_eq!(
            stderr.matches("opening ").count(),
            1,
            "{command:?}: {stderr}"
        );
        assert_eq!(
            stderr.matches(reason.trim_end()).count(),
            1,
            "{command:?}: {stderr}"
        );
    }
}
