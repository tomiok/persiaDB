//! `persia gc` as a real process (ROADMAP 10.4.5; SPEC §9.3, §9.5): killed mid-run, beside reader processes, beside
//! writer processes, and in a seeded soak. The children are the `persia` binary itself and this test binary
//! re-executed (`blob_support`), which report each step on stdout and wait on stdin, so no test sleeps.
//!
//! Invariants:
//! 1. **Crash safety** (`kill_9_of_persia_gc_keeps_every_referenced_blob_and_a_rerun_completes`): seeded rounds on
//!    one database. Each round, a writer (this process) replaces the big documents, stores and deletes a pure-garbage
//!    one, and puts, replaces and deletes small ones (sizes 0 B to 200 KiB and around the 4 MiB chunk, some content
//!    duplicated), commits, and sometimes leaves an uncommitted `Fsync` tail for `persia gc`'s recovery to replay.
//!    Then `persia gc` runs and is killed (SIGKILL) at a point the parent observes on the file system, with no
//!    timer, each kind in turn with seeded parameters: right after the spawn, after a seeded number of directory polls
//!    (the open, the mark, the lease scan), once the rewrite's temporary file `<pack>.tmp.*` appears, once it holds a
//!    seeded number of bytes (mid-copy or in its sync), or once the pack's inode changed (after the rename: the
//!    directory sync, the close); one run in six is not killed. Where each kill landed is printed per round, and the
//!    test fails unless some landed before any rewrite file and some mid-rewrite. After each kill:
//!    - `persia verify --deep` passes on the files as the kill left them: every reference bound, every frame's
//!      checksum right, every `BlobIndex` frame's chunks present and matching its manifest (so no manifest is left
//!      without its chunks), every referenced blob re-hashed against its id;
//!    - a pack whose inode did not change is a prefix of the pack before the run (the rewrite is never in place;
//!      the open may truncate the chunks a deduplicated put staged after `log_end`, SPEC §9.3); a replaced one holds
//!      exactly the referenced blobs, with no orphan chunk;
//!    - a read-only open shows exactly the documents of the model, each blob byte-identical to what was put;
//!    - a rerun of `persia gc` completes (status 0, not held back, no missing blob, `marked` equal to the blobs the
//!      references name), leaves no temporary file behind, and when it rewrote, the pack holds exactly the referenced
//!      blobs; `persia verify` and the reads pass again after it.
//! 2. **Reader processes** (SPEC §9.3 "Reader leases", §9.5): a reader process whose lease is behind the committed
//!    seq holds the sweep back (nothing deleted, the pack byte-identical, the report's reader counts say so) and keeps
//!    reading the blobs of documents the writer deleted; once it refreshes, `persia gc` sweeps and the reader reads on
//!    after the rewrite, and after a refresh that reopens the replaced pack. A reader at exactly the committed seq
//!    lets the sweep run and reads on the same way; a killed reader's lease is stale and the next run removes it.
//! 3. **Writer processes**: while a writer process holds the database, `persia gc` exits 1 and changes nothing;
//!    while a `persia gc` (stopped with `SIGSTOP` mid-rewrite) holds it, a writer process's open fails on the
//!    container's lock and a second `persia gc` exits 1, and neither changes a byte; once resumed, the first one
//!    completes.
//! 4. **Soak** (`seeded_soak_of_puts_deletes_and_replaces_interleaved_with_persia_gc`): seeded rounds of puts,
//!    replaces and deletes with blobs (`Fsync` and `Async`) across several commits, each followed by `persia gc`.
//!    After each run every live document's blob reads back byte-identical, the report marks exactly the blobs the
//!    references name and misses none, and either the pack was rewritten (it then holds exactly the referenced blobs,
//!    no orphan chunk, and `deleted` counts every unreferenced manifest the pack had) or the dead bytes were below the
//!    default ratio (nothing deleted, every manifest kept: by design, SPEC §9.3, so an unreferenced manifest survives
//!    only such a run).
//! 5. **A registered analyzer** (`kill_9_of_persia_gc_on_a_registered_analyzer_database_loses_no_blob`, ROADMAP
//!    10.4.7, ADR-0069): `persia gc` opens a database whose schema names an analyzer it lacks with the mark-only open.
//!    While an unflushed WAL record of such a collection is left, it is refused (ROADMAP 10.4.8: status 1, nothing
//!    written) and the application reads that record's blob; once the application has closed the database, `persia
//!    gc` is killed at each kind of point above: `verify --deep` passes, the application reads every blob, and a rerun
//!    completes.
//! 6. **A registered analyzer beside a plain collection** (ROADMAP 10.4.7): `notes` names `tags@1`, `plain` does not.
//!    - Soak (`seeded_soak_of_application_sessions_with_a_registered_analyzer_interleaved_with_gc`): seeded application
//!      sessions (puts, replacements, deletions with blobs in both, commits, or a drop with a synced, uncommitted
//!      tail), each followed by `persia gc --grace 2h` or the internal mark-only open with a seeded small memtable
//!      (which may flush `plain`). A session that leaves a `notes` record in the WAL refuses either (ROADMAP 10.4.8:
//!      the container and the pack byte-identical); the application then closes the database and `persia gc`
//!      collects. No live blob is deleted, `verify --deep` passes, `marked` equals the references, a GC that runs
//!      leaves the `notes` memtable and segments as they were, and the real analyzer's terms find every note.
//!    - A reader process with the application's analyzers holds a lease beside `persia gc`: a `notes` WAL record
//!      refuses the run (nothing written, the reader reads on); after the application's commit the lease is behind,
//!      current after its refresh, and stays current over uncommitted `plain` changes; nothing it shows is swept while
//!      it shows it.
//!    - `persia gc` killed (SIGKILL) while its open's replay flushes a `plain` backlog over the default memtable:
//!      nothing is lost and a rerun completes.
//!    - `persia gc` killed (SIGKILL) during its open's pre-scan of the same backlog with a `notes` record after it
//!      (ROADMAP 10.4.8), at points observed in the bytes it has read: the container and the pack are byte-identical
//!      after every kill and every refused rerun, the `notes` record is a WAL record, and once the application has
//!      closed the database `persia gc` collects.
//! 7. **Application processes killed beside `persia gc` and `persia compact`** (ROADMAP 10.4.8):
//!    - Soak (`seeded_soak_of_killed_application_processes_with_persia_gc_and_compact`): seeded application processes
//!      (`tags-app`) that commit and exit, drop the handle, or are killed (SIGKILL) mid-stream; a model of the
//!      acknowledged operations (and of the prefix of the unacknowledged ones that landed) says whether the WAL holds a
//!      pending `notes` record. Then `persia gc --grace 2h` and `persia compact` are refused exactly while it does
//!      (writing nothing but a tail repair) and otherwise run, beside a reader process now and then (held back exactly
//!      while it is behind); every acknowledged document and blob reads back through the application's open.
//!    - The application's open and close after a refusal (its replay flushes a `plain` backlog, its close flushes the
//!      note), killed (SIGKILL) at observed points: per the committed seq the note is pending or not, the commands are
//!      refused or run accordingly, and the application's next open loses nothing.
//!    - `persia compact` killed (SIGKILL) while its open flushes a `plain` backlog (no pending `notes` record) and
//!      during its rewrite: nothing is lost, a rerun and `persia container sweep` complete, `persia gc` collects.
//!
//! Skipped (with the reason printed) where locks cannot be judged (`locks_per_handle`, ADR-0054 item 13): the reader
//! scenarios need a reader's lock to be judged.
//!
//! Seeds: `PERSIA_TEST_SEED` (printed) sets the schedules; `PERSIA_TEST_KILLS` and `PERSIA_TEST_ROUNDS` override the
//! crash rounds and the soak rounds. A replay reproduces the schedule (operations, sizes, kill points), not the exact
//! instant a kill lands. On a failure the temp dir is kept and its path printed.
#![cfg(unix)] // SIGKILL / SIGSTOP, `flock` locks, inode numbers.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::print_stderr,
    clippy::too_many_lines
)] // Tests: inputs are generated or fixed.

mod blob_support;

use std::collections::{BTreeMap, BTreeSet};
use std::io::{BufRead, Read};
use std::os::unix::fs::MetadataExt;
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::time::Instant;

use blob_support::{
    CHUNK, COLLECTION, ChildIo, KeptOnFailure, Rng, base_seed, chain, child_env, content,
    env_count, hash_str, live_ids, persia, pick_size, report, row, serial, verify_ok, wait_for_eof,
};
use persia::internal::documents::{Blob, BlobDatabase, Error, ReadOnlyBlobDatabase};
use persia_engine::analysis::{Analyzer, AnalyzerRegistry, WhitespaceTokenizer};
use persia_engine::db::{DatabaseError, DatabaseOptions, ReadOnlyDatabase};
use persia_engine::document::{Document, Value};
use persia_engine::schema::{CollectionSchema, SchemaBuilder};
use persia_engine::wal::Durability;
use persia_storage::container::{ContainerFile, Error as ContainerError};
use serde_json::Value as Json;

#[cfg(not(feature = "slow"))]
const KILLS: u64 = 12;
#[cfg(feature = "slow")]
const KILLS: u64 = 48;

#[cfg(not(feature = "slow"))]
const SOAK_ROUNDS: u64 = 10;
#[cfg(feature = "slow")]
const SOAK_ROUNDS: u64 = 48;

/// Writer operations per soak round.
const SOAK_OPS: u64 = 30;

/// The `(size, content seed)` pairs some puts reuse: duplicates, deduplicated at bind, across rounds and runs.
const POOL: [(u64, u64); 3] = [(1000, 11), (70_000, 22), (1, 33)];

/// The live documents of a scenario: id to the `(size, content seed)` of its blob.
type Model = BTreeMap<String, (u64, u64)>;

// ---------------------------------------------------------------------------------------------------------------
// Child roles
// ---------------------------------------------------------------------------------------------------------------

/// The entry point of every child process; a no-op in a normal test run.
#[test]
fn child_role() {
    let Some(env) = child_env() else {
        return;
    };
    match env.role.as_str() {
        "reader" => reader(&env.path),
        "holder" => holder(&env.path),
        "try-writer" => try_writer(&env.path),
        "tags-reader" => tags_reader(&env.path),
        "tags-app" => tags_app(&env.path),
        other => panic!("unknown child role {other}"),
    }
}

/// The blob of reader-scenario document `id`: about 48 KiB, distinct per id, a pure function of it.
fn reader_bytes(id: &str) -> Vec<u8> {
    let h = hash_str(id);
    content((48 << 10) + h % 4096, h)
}

/// Every blob `ro`'s documents reference, read whole and checked: `<seq> docs=<n> bad=<what>`, where `bad` lists any
/// read error, other bytes, or a document without a blob (by id and the error's debug form, for the log only).
fn read_all(ro: &ReadOnlyBlobDatabase) -> String {
    let snapshot = ro.database().snapshot();
    let c = snapshot.collection(COLLECTION).unwrap();
    let ids = live_ids(&snapshot, COLLECTION);
    let mut bad = Vec::new();
    for id in &ids {
        let doc = c.get(id).unwrap().unwrap();
        let Some(blob) = doc.blob_ref() else {
            bad.push(format!("{id}:no-blob-ref"));
            continue;
        };
        let got = ro.get_blob(blob).map(|mut r| {
            let mut out = Vec::new();
            r.read_to_end(&mut out).map(|_| out)
        });
        match got {
            Ok(Ok(out)) if out == reader_bytes(id) => {}
            Ok(Ok(_)) => bad.push(format!("{id}:other-bytes")),
            Ok(Err(e)) => bad.push(format!("{id}:{}", format!("{e:?}").replace(' ', "_"))),
            Err(e) => bad.push(format!("{id}:{}", format!("{e:?}").replace(' ', "_"))),
        }
    }
    format!(
        "{} docs={} bad={}",
        ro.database().seq(),
        ids.len(),
        bad.join(",")
    )
}

/// A reader process: opens read-only (taking a reader lease) and reports `ready <seq>`, then per stdin line:
/// `read` reports `read <read_all>`; `refresh` refreshes with a new read-only open and reports
/// `refreshed <read_all>`, or `refresh-error <e>`.
fn reader(path: &Path) {
    let options = DatabaseOptions::default();
    let mut ro = ReadOnlyBlobDatabase::open(path, &options).unwrap();
    assert!(ro.lease().is_some(), "the reader holds a lease");
    report(&format!("ready {}", ro.database().seq()));
    for line in std::io::stdin().lock().lines() {
        let line = line.unwrap();
        match line.as_str() {
            "read" => report(&format!("read {}", read_all(&ro))),
            "refresh" => {
                let reopened = ReadOnlyDatabase::open(path, &options.registry).unwrap();
                match ro.refresh(reopened) {
                    Ok(_) => report(&format!("refreshed {}", read_all(&ro))),
                    Err(e) => report(&format!("refresh-error {e:?}").replace('\n', " ")),
                }
            }
            other => panic!("reader: unknown command {other}"),
        }
    }
}

/// Holds the database read-write (both writer locks) until stdin closes; reports `opened`.
fn holder(path: &Path) {
    let db = BlobDatabase::open(path, DatabaseOptions::default()).unwrap();
    report("opened");
    wait_for_eof();
    drop(db);
}

/// Tries one read-write open and reports `locked` (the container's writer lock), or `opened` / `error <e>`.
fn try_writer(path: &Path) {
    match BlobDatabase::open(path, DatabaseOptions::default()) {
        Err(Error::Database(e))
            if matches!(*e, DatabaseError::Container(ContainerError::Locked)) =>
        {
            report("locked");
        }
        Ok(db) => {
            report("opened");
            drop(db);
        }
        Err(e) => report(&format!("error {e:?}").replace('\n', " ")),
    }
    wait_for_eof();
}

// ---------------------------------------------------------------------------------------------------------------
// Parent helpers
// ---------------------------------------------------------------------------------------------------------------

fn arg(p: &Path) -> &str {
    p.to_str().unwrap()
}

/// The pack beside the container at `path`.
fn pack(path: &Path) -> PathBuf {
    persia::internal::pack_path(path)
}

/// A database at `<dir>/app.persia` with the collection, committed, and no pack.
fn create(dir: &Path) -> PathBuf {
    let path = dir.join("app.persia");
    let mut db = BlobDatabase::create(&path, DatabaseOptions::default()).unwrap();
    db.log_mut()
        .create_collection(SchemaBuilder::new(COLLECTION).build().unwrap())
        .unwrap();
    db.commit().unwrap();
    path
}

/// Whether the file system under `dir` lets the writer judge a lease by its lock (ADR-0054 item 13); printed when not.
fn locks_judged(dir: &Path) -> bool {
    let probe = dir.join("locks-probe");
    let file = std::fs::File::create(&probe).unwrap();
    let judged = ContainerFile::locks_per_handle(&file);
    drop(file);
    std::fs::remove_file(&probe).unwrap();
    if !judged {
        eprintln!(
            "skipped: locks cannot be judged on the file system under {}",
            dir.display()
        );
    }
    judged
}

/// Sends `SIGSTOP` or `SIGCONT` to `pid` with the `kill` utility (this crate has no `libc`).
fn signal(pid: u32, sig: &str) {
    let status = Command::new("kill")
        .args([sig, &pid.to_string()])
        .status()
        .unwrap();
    assert!(status.success(), "kill {sig} {pid}: {status}");
}

/// The pack rewrite's temporary files beside the pack (`<name>.persia.blobs.tmp.*`, SPEC §9.3) and their sizes. A
/// file removed between the listing and its size is skipped.
fn temp_files(path: &Path) -> Vec<(PathBuf, u64)> {
    let dir = path.parent().unwrap();
    let mut prefix = pack(path).file_name().unwrap().to_owned();
    prefix.push(".tmp.");
    let prefix = prefix.to_str().unwrap().to_owned();
    let mut out = Vec::new();
    for entry in std::fs::read_dir(dir).unwrap() {
        let entry = entry.unwrap();
        if entry.file_name().to_str().unwrap().starts_with(&prefix)
            && let Ok(m) = entry.metadata()
        {
            out.push((entry.path(), m.len()));
        }
    }
    out
}

/// The pack's inode number.
fn pack_inode(path: &Path) -> u64 {
    std::fs::metadata(pack(path)).unwrap().ino()
}

/// `persia gc --json <path>`, spawned, with its stdout and stderr piped (it writes them only at its end).
fn spawn_gc(path: &Path) -> Child {
    Command::new(env!("CARGO_BIN_EXE_persia"))
        .args(["gc", arg(path), "--json"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap()
}

/// The JSON report of a `persia gc` that exited 0.
fn gc_report(out: &Output, ctx: &str) -> Json {
    assert!(
        out.status.success(),
        "{ctx}: persia gc exited {:?}: {}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );
    let text = String::from_utf8(out.stdout.clone()).unwrap();
    assert_eq!(text.lines().count(), 1, "{ctx}: {text}");
    serde_json::from_str(&text).unwrap()
}

/// `persia gc --json <path>`, which must succeed: its report.
fn gc_ok(path: &Path, ctx: &str) -> Json {
    gc_report(&persia(&["gc", arg(path), "--json"]), ctx)
}

/// `persia gc --json <path>` exits 1, refused for a pending record of a collection whose analyzer it lacks (ROADMAP
/// 10.4.8): it says so and what to do, writes no report, and leaves the container and the pack byte-identical.
fn gc_refused(path: &Path, ctx: &str) {
    let before = (std::fs::read(path).unwrap(), std::fs::read(pack(path)).ok());
    let out = persia(&["gc", arg(path), "--json"]);
    check_refused(&out, ctx);
    let after = (std::fs::read(path).unwrap(), std::fs::read(pack(path)).ok());
    assert!(
        after == before,
        "{ctx}: the refused persia gc wrote to the container or the pack"
    );
}

/// The output of a `persia gc` refused for a pending record (ROADMAP 10.4.8): status 1, no report, the hint.
fn check_refused(out: &Output, ctx: &str) {
    let err = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "{ctx}: {err}");
    assert!(out.stdout.is_empty(), "{ctx}: a report was written");
    assert!(
        err.contains("open the database with its application and close it, then retry"),
        "{ctx}: {err}"
    );
}

/// The application (with `tags@1`) opens the database at `path` and closes it, committing: what a refusal's hint asks.
fn close_with_the_application(path: &Path) {
    let mut db = BlobDatabase::open(path, tags_options()).unwrap();
    db.commit().unwrap();
}

/// What `persia verify` reported about the blobs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Verified {
    /// Distinct blobs the references name.
    referenced: u64,
    /// Blobs the pack has bound.
    bound: u64,
    /// `BlobChunk` frames no bound blob names.
    orphan_chunks: u64,
    /// `BlobIndex` frames.
    indexes: u64,
}

/// The leading number of `text`.
fn lead(text: &str) -> u64 {
    text.split(|c: char| !c.is_ascii_digit())
        .next()
        .unwrap()
        .parse()
        .unwrap_or_else(|e| panic!("no number at the start of {text:?}: {e}"))
}

/// `persia verify [--deep] <path>`, which must pass: its blob counts.
fn verify(path: &Path, deep: bool, ctx: &str) -> Verified {
    let args: &[&str] = if deep { &["--deep"] } else { &[] };
    let rows = verify_ok(args, path, ctx);
    assert_eq!(row(&rows, "verify"), "ok", "{ctx}");
    // `<references> to <blobs> blobs`, `<n> blobs bound`, `<f> frames: <c> chunks (<o> orphans), <i> indexes`.
    let refs = row(&rows, "references");
    let referenced = lead(refs.split_once(" to ").unwrap().1);
    let bound = lead(row(&rows, "pack"));
    let scan = row(&rows, "scan");
    let orphan_chunks = lead(scan.split_once('(').unwrap().1);
    let indexes = lead(scan.rsplit_once(", ").unwrap().1);
    Verified {
        referenced,
        bound,
        orphan_chunks,
        indexes,
    }
}

/// A read-only open shows exactly the documents of `model`, each blob read whole and byte-identical.
fn check_reads(path: &Path, model: &Model, ctx: &str) {
    let ro = ReadOnlyBlobDatabase::open(path, &DatabaseOptions::default())
        .unwrap_or_else(|e| panic!("{ctx}: read-only open: {}", chain(&e)));
    let snapshot = ro.database().snapshot();
    let shown = live_ids(&snapshot, COLLECTION);
    let expected: BTreeSet<String> = model.keys().cloned().collect();
    assert_eq!(shown, expected, "{ctx}: the documents shown");
    let c = snapshot.collection(COLLECTION).unwrap();
    for (id, &(size, cseed)) in model {
        let doc = c.get(id).unwrap().unwrap();
        let blob = doc
            .blob_ref()
            .unwrap_or_else(|| panic!("{ctx}: {id} has no blob"));
        assert_eq!(blob.size(), size, "{ctx}: {id}: size");
        let mut out = Vec::new();
        ro.get_blob(blob)
            .unwrap_or_else(|e| panic!("{ctx}: get_blob({id}): {}", chain(&e)))
            .read_to_end(&mut out)
            .unwrap_or_else(|e| panic!("{ctx}: reading {id}'s blob: {}", chain(&e)));
        assert!(
            out == content(size, cseed),
            "{ctx}: {id}: blob {} reads back other bytes ({} of {size})",
            blob.blob_id(),
            out.len()
        );
    }
}

/// Puts document `$id` with the blob `content($size, $cseed)` at `$durability`, and records it in `$model`.
macro_rules! put {
    ($db:expr, $model:expr, $id:expr, $size:expr, $cseed:expr, $durability:expr) => {{
        let (id, size, cseed): (&str, u64, u64) = ($id, $size, $cseed);
        let bytes = content(size, cseed);
        $db.put(
            COLLECTION,
            &Document::new(id),
            Blob::from_reader(&bytes[..]),
            $durability,
        )
        .unwrap();
        $model.insert(id.to_owned(), (size, cseed));
    }};
}

/// Deletes document `$id` at `$durability`, releases its pins, and drops it from `$model`.
macro_rules! delete {
    ($db:expr, $model:expr, $id:expr, $durability:expr) => {{
        let id: &str = $id;
        $db.log_mut().delete(COLLECTION, id, $durability).unwrap();
        $db.release_durable();
        $model.remove(id);
    }};
}

/// A small document's blob: a seeded size of at most 200 KiB, or a pooled duplicate.
fn small_blob(rng: &mut Rng) -> (u64, u64) {
    if rng.chance(15) {
        POOL[usize::try_from(rng.range(0, POOL.len() as u64)).unwrap()]
    } else {
        (pick_size(rng, 0), rng.next_u64())
    }
}

/// A random document id of `model` whose id starts with `prefix`, if any.
fn pick_id(rng: &mut Rng, model: &Model, prefix: &str) -> Option<String> {
    let ids: Vec<&String> = model.keys().filter(|id| id.starts_with(prefix)).collect();
    if ids.is_empty() {
        return None;
    }
    let i = usize::try_from(rng.range(0, ids.len() as u64)).unwrap();
    Some(ids[i].clone())
}

// ---------------------------------------------------------------------------------------------------------------
// 1. Crash safety
// ---------------------------------------------------------------------------------------------------------------

/// When the parent kills a `persia gc` run (observed on the file system, never timed).
#[derive(Debug, Clone, Copy)]
enum KillAt {
    /// Right after the spawn.
    Spawned,
    /// After this many directory polls.
    Polls(u64),
    /// Once a rewrite temporary file is listed.
    TempSeen,
    /// Once a rewrite temporary file holds at least this many bytes.
    TempBytes(u64),
    /// Once the pack's inode changed (the rename happened).
    Renamed,
    /// Not killed.
    Never,
}

/// What became of one `persia gc` run.
#[derive(Debug)]
enum Ended {
    /// Killed: whether a temporary file was listed, and whether the pack had been renamed, at the last poll.
    Killed { temp: bool, renamed: bool },
    /// It exited first: its output.
    Exited(Output),
}

/// Runs `persia gc` on `path` and kills it at `at`, polling the directory in a loop (no sleep) until then.
fn run_gc_until(path: &Path, at: KillAt) -> Ended {
    let inode = pack_inode(path);
    let mut guard = Reaped(Some(spawn_gc(path)));
    let mut polls = 0_u64;
    loop {
        let child = guard.0.as_mut().unwrap();
        if child.try_wait().unwrap().is_some() {
            let child = guard.0.take().unwrap();
            return Ended::Exited(child.wait_with_output().unwrap());
        }
        let temps = temp_files(path);
        let renamed = std::fs::metadata(pack(path)).is_ok_and(|m| m.ino() != inode);
        let hit = match at {
            KillAt::Spawned => true,
            KillAt::Polls(n) => polls >= n,
            KillAt::TempSeen => !temps.is_empty(),
            KillAt::TempBytes(b) => temps.iter().any(|(_, len)| *len >= b),
            KillAt::Renamed => renamed,
            KillAt::Never => false,
        };
        if hit {
            let mut child = guard.0.take().unwrap();
            child.kill().unwrap(); // SIGKILL; also succeeds on a child that exited but is not reaped yet.
            let out = child.wait_with_output().unwrap();
            if out.status.signal().is_none() {
                return Ended::Exited(out); // It exited by itself between the poll and the kill.
            }
            return Ended::Killed {
                temp: !temps.is_empty(),
                renamed,
            };
        }
        polls += 1;
    }
}

#[derive(Debug, Default)]
struct CrashStats {
    runs: u64,
    killed: u64,
    killed_before_rewrite: u64,
    killed_mid_rewrite: u64,
    killed_after_rename: u64,
    exited: u64,
    stale_temps: u64,
    truncated_tails: u64,
    reruns_done: u64,
    reruns_below_ratio: u64,
    tails: u64,
}

/// One writer round of the crash scenario on `path`: replaces the big documents, stores and deletes a garbage one,
/// churns small ones, commits, and maybe leaves an uncommitted `Fsync` tail. Keeps the dead bytes at least the kept
/// ones after the first round (the big documents' old versions plus the garbage one outweigh the small live ones), so
/// a run reaches the default rewrite ratio from then on.
fn crash_round(path: &Path, round: u64, rng: &mut Rng, model: &mut Model, stats: &mut CrashStats) {
    let mut db = BlobDatabase::open(path, DatabaseOptions::default()).unwrap();
    for k in 0..2 {
        let size = [CHUNK - 1, CHUNK, CHUNK + 1][usize::try_from(rng.range(0, 3)).unwrap()];
        put!(
            db,
            model,
            &format!("big-{k}"),
            size,
            rng.next_u64(),
            Durability::Fsync
        );
    }
    let garbage = format!("garbage-{round}");
    put!(
        db,
        model,
        &garbage,
        2 * CHUNK + rng.range(1, 1 << 16),
        rng.next_u64(),
        Durability::Fsync
    );
    delete!(db, model, &garbage, Durability::Fsync);
    for n in 0..rng.range(4, 12) {
        let small = model.keys().filter(|id| id.starts_with("s-")).count();
        let roll = rng.range(0, 100);
        if roll < 50 && small < 12 {
            let (size, cseed) = small_blob(rng);
            put!(
                db,
                model,
                &format!("s-{round}-{n}"),
                size,
                cseed,
                Durability::Fsync
            );
        } else if roll < 75
            && let Some(id) = pick_id(rng, model, "s-")
        {
            let (size, cseed) = small_blob(rng);
            put!(db, model, &id, size, cseed, Durability::Fsync);
        } else if let Some(id) = pick_id(rng, model, "s-") {
            delete!(db, model, &id, Durability::Fsync);
        }
    }
    db.commit().unwrap();
    if rng.chance(40) {
        // An uncommitted tail, logged `Fsync`: `persia gc`'s open replays it, and its mark keeps what it names.
        stats.tails += 1;
        for n in 0..rng.range(1, 4) {
            match (rng.range(0, 3), pick_id(rng, model, "s-")) {
                (0, Some(id)) => delete!(db, model, &id, Durability::Fsync),
                (1, Some(id)) => {
                    let (size, cseed) = small_blob(rng);
                    put!(db, model, &id, size, cseed, Durability::Fsync);
                }
                _ => {
                    let (size, cseed) = small_blob(rng);
                    put!(
                        db,
                        model,
                        &format!("s-{round}-t{n}"),
                        size,
                        cseed,
                        Durability::Fsync
                    );
                }
            }
        }
    }
    drop(db);
}

/// The checks of a `persia gc` run's end (module docs, invariant 1) that hold whatever its outcome.
fn check_after_run(path: &Path, model: &Model, deep: bool, ctx: &str) -> Verified {
    let v = verify(path, deep, ctx);
    assert!(v.bound >= v.referenced, "{ctx}: {v:?}");
    check_reads(path, model, ctx);
    v
}

/// One round's `persia gc` run, killed at `at`, and the checks after it, then the rerun and its checks.
fn crash_run(path: &Path, at: KillAt, model: &Model, stats: &mut CrashStats, ctx: &str) {
    let pack_before = std::fs::read(pack(path)).unwrap();
    let inode_before = pack_inode(path);
    stats.runs += 1;
    let ended = match run_gc_until(path, at) {
        Ended::Exited(out) => {
            stats.exited += 1;
            let done = gc_report(&out, ctx);
            assert_eq!(done["held_back"], false, "{ctx}: {done}");
            assert_eq!(done["missing"], serde_json::json!([]), "{ctx}: {done}");
            format!("exited, rewrite {}", done["rewrite"]["outcome"])
        }
        Ended::Killed { temp, renamed } => {
            stats.killed += 1;
            let at = match (temp, renamed) {
                (_, true) => {
                    stats.killed_after_rename += 1;
                    "after the rename"
                }
                (true, false) => {
                    stats.killed_mid_rewrite += 1;
                    "mid-rewrite"
                }
                (false, false) => {
                    stats.killed_before_rewrite += 1;
                    "before any rewrite file"
                }
            };
            stats.stale_temps += u64::try_from(temp_files(path).len()).unwrap();
            format!("killed {at}")
        }
    };
    let ctx_kill = format!("{ctx}: after the run");
    let v = check_after_run(path, model, true, &ctx_kill);
    if pack_inode(path) == inode_before {
        // The open may truncate the chunks a deduplicated put staged after `log_end` (SPEC §9.3), nothing else.
        let now = std::fs::read(pack(path)).unwrap();
        let first_diff = now.iter().zip(&pack_before).position(|(a, b)| a != b);
        assert!(
            pack_before.starts_with(&now),
            "{ctx_kill}: the pack was not replaced, yet its bytes changed (the rewrite is never in place): \
             {} -> {} bytes, first difference at {first_diff:?}",
            pack_before.len(),
            now.len()
        );
        stats.truncated_tails += u64::from(now.len() < pack_before.len());
    } else {
        assert_eq!(v.bound, v.referenced, "{ctx_kill}: replaced pack {v:?}");
        assert_eq!(v.orphan_chunks, 0, "{ctx_kill}: replaced pack {v:?}");
        assert_eq!(v.indexes, v.bound, "{ctx_kill}: replaced pack {v:?}");
    }

    // The rerun completes, sweeps any temporary file the kill left, and leaves exactly the referenced blobs when it
    // rewrites.
    let ctx_rerun = format!("{ctx}: rerun");
    let again = gc_ok(path, &ctx_rerun);
    assert_eq!(again["held_back"], false, "{ctx_rerun}: {again}");
    assert_eq!(
        again["missing"],
        serde_json::json!([]),
        "{ctx_rerun}: {again}"
    );
    assert_eq!(
        again["marked"]["blobs"], v.referenced,
        "{ctx_rerun}: {again}"
    );
    assert!(
        temp_files(path).is_empty(),
        "{ctx_rerun}: temporary files left: {:?}",
        temp_files(path)
    );
    let after = check_after_run(path, model, false, &ctx_rerun);
    eprintln!(
        "{ctx}: {ended}; rerun rewrite {}",
        again["rewrite"]["outcome"]
    );
    match again["rewrite"]["outcome"].as_str().unwrap() {
        "done" => {
            stats.reruns_done += 1;
            assert_eq!(after.bound, after.referenced, "{ctx_rerun}: {after:?}");
            assert_eq!(after.orphan_chunks, 0, "{ctx_rerun}: {after:?}");
            assert_eq!(
                again["deleted"]["blobs"],
                v.bound - v.referenced,
                "{ctx_rerun}: {again}"
            );
        }
        "below_ratio" => {
            stats.reruns_below_ratio += 1;
            assert_eq!(again["deleted"]["blobs"], 0, "{ctx_rerun}: {again}");
            assert_eq!(after.bound, v.bound, "{ctx_rerun}: {after:?}");
        }
        other => panic!("{ctx_rerun}: rewrite {other}: {again}"),
    }
}

#[test]
fn kill_9_of_persia_gc_keeps_every_referenced_blob_and_a_rerun_completes() {
    if child_env().is_some() {
        return;
    }
    let _serial = serial();
    let seed = base_seed(0x5eed_1045_9c01);
    let kills = env_count("PERSIA_TEST_KILLS", KILLS);
    let started = Instant::now();
    let dir = KeptOnFailure::new();
    let path = create(dir.path());
    let mut rng = Rng(seed);
    let mut model = Model::new();
    let mut stats = CrashStats::default();
    for round in 0..kills {
        crash_round(&path, round, &mut rng, &mut model, &mut stats);
        // Every kind of kill point in turn (the first round's run is below the ratio: no old big versions yet), with
        // seeded parameters.
        let at = match (round + 5) % 6 {
            0 => KillAt::Spawned,
            1 => KillAt::Polls(rng.range(1, 400)),
            2 => KillAt::TempSeen,
            3 => KillAt::TempBytes(rng.range(12_288, 3 * CHUNK)),
            4 => KillAt::Renamed,
            _ => KillAt::Never,
        };
        let ctx = format!("seed {seed} round {round} ({at:?})");
        crash_run(&path, at, &model, &mut stats, &ctx);
    }
    eprintln!(
        "{stats:?}, {} documents, pack {} MiB, total {:.1?}",
        model.len(),
        std::fs::metadata(pack(&path)).unwrap().len() >> 20,
        started.elapsed()
    );
    assert!(
        stats.killed_mid_rewrite > 0,
        "no kill landed inside a rewrite: {stats:?}"
    );
    assert!(
        stats.killed_before_rewrite > 0,
        "no kill landed before a rewrite file: {stats:?}"
    );
}

/// The options of an application that registers `tags@1`.
fn tags_options() -> DatabaseOptions {
    let mut registry = AnalyzerRegistry::builtin();
    registry
        .register("tags", 1, Analyzer::builder(WhitespaceTokenizer).build())
        .unwrap();
    DatabaseOptions {
        registry,
        ..DatabaseOptions::default()
    }
}

/// A database at `<dir>/app.persia` whose collection `COLLECTION` has a `tags` field naming `tags@1`: `seg` with its
/// blob committed in a segment, three garbage blobs (their documents deleted and committed: three quarters of the
/// pack's chunk bytes, so a run rewrites), and `wal` with its blob logged `Fsync` and never committed, so only the WAL
/// references it. The live documents and their `(size, content seed)`.
fn registered_analyzer_database(dir: &Path) -> (PathBuf, Model) {
    let path = dir.join("app.persia");
    let options = tags_options();
    let schema = CollectionSchema::from_json_in(
        &format!(r#"{{"name": "{COLLECTION}", "fields": {{"tags": {{"type": "text", "analyzer": "tags"}}}}}}"#),
        &options.registry,
    )
    .unwrap();
    let tags = schema.field("tags").unwrap().id();
    let tagged = |id: &str| Document::new(id).with(tags, Value::String("a b".into()));
    let mut db = BlobDatabase::create(&path, options).unwrap();
    db.log_mut().create_collection(schema.clone()).unwrap();
    let mut model = Model::new();
    let put = |db: &mut BlobDatabase<_>, id: &str, size: u64, cseed: u64| {
        let bytes = content(size, cseed);
        db.put(
            COLLECTION,
            &tagged(id),
            Blob::from_reader(&bytes[..]),
            Durability::Fsync,
        )
        .unwrap();
        (id.to_owned(), (size, cseed))
    };
    let (id, blob) = put(&mut db, "seg", CHUNK + 1000, 1);
    model.insert(id, blob);
    for (n, id) in ["g1", "g2", "g3"].into_iter().enumerate() {
        put(&mut db, id, CHUNK + 1000, 10 + n as u64);
    }
    db.commit().unwrap();
    for id in ["g1", "g2", "g3"] {
        db.log_mut()
            .delete(COLLECTION, id, Durability::Fsync)
            .unwrap();
    }
    db.commit().unwrap();
    let (id, blob) = put(&mut db, "wal", CHUNK / 2, 2);
    model.insert(id, blob);
    drop(db);
    (path, model)
}

/// `persia stats --json <path>`, which must succeed.
fn stats_json(path: &Path) -> Json {
    let out = persia(&["stats", arg(path), "--json"]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).unwrap()
}

/// The application's read-only open (with `tags@1`) shows exactly `model`'s documents, `wal_documents` of them WAL
/// records (`wal` before the application closed the database), each blob byte-identical.
fn check_app_reads(path: &Path, model: &Model, wal_documents: u64, ctx: &str) {
    let ro = ReadOnlyBlobDatabase::open(path, &tags_options())
        .unwrap_or_else(|e| panic!("{ctx}: read-only open: {}", chain(&e)));
    let snapshot = ro.database().snapshot();
    let expected: BTreeSet<String> = model.keys().cloned().collect();
    assert_eq!(live_ids(&snapshot, COLLECTION), expected, "{ctx}");
    let c = snapshot.collection(COLLECTION).unwrap();
    let stats = stats_json(path);
    assert_eq!(
        stats["collections"][0]["wal_documents"], wal_documents,
        "{ctx}: the WAL records: {stats}"
    );
    for (id, &(size, cseed)) in model {
        let doc = c.get(id).unwrap().unwrap();
        let blob = doc.blob_ref().unwrap();
        let mut out = Vec::new();
        ro.get_blob(blob)
            .unwrap_or_else(|e| panic!("{ctx}: get_blob({id}): {}", chain(&e)))
            .read_to_end(&mut out)
            .unwrap();
        assert!(out == content(size, cseed), "{ctx}: {id}: other bytes");
    }
}

/// ROADMAP 10.4.7, ADR-0069 item 5: `persia gc` on a database whose schema names a registered analyzer (the mark-only
/// open, with stand-ins). Flipped by ROADMAP 10.4.8: while the `wal` record is left in the WAL, the run is refused
/// (status 1, the container and the pack byte-identical) and the application reads that record's blob; once the
/// application has closed the database, `persia gc` is killed (SIGKILL) at each kind of point the parent observes on
/// the file system, with no timer. After each kill `verify --deep` passes, a pack whose inode did not change is a
/// prefix of the pack before the run (the rewrite is never in place), the application reads every document and blob;
/// a rerun completes and leaves exactly the two referenced blobs.
#[test]
fn kill_9_of_persia_gc_on_a_registered_analyzer_database_loses_no_blob() {
    if child_env().is_some() {
        return;
    }
    let _serial = serial();
    let seed = base_seed(0x5eed_1047_0001);
    let mut rng = Rng(seed);
    let points = [
        KillAt::Spawned,
        KillAt::Polls(rng.range(1, 400)),
        KillAt::TempSeen,
        KillAt::TempBytes(rng.range(12_288, CHUNK)),
        KillAt::Renamed,
        KillAt::Never,
    ];
    let mut killed_mid_rewrite = 0;
    for at in points {
        let ctx = format!("seed {seed} ({at:?})");
        let dir = KeptOnFailure::new();
        let (path, model) = registered_analyzer_database(dir.path());
        gc_refused(&path, &ctx);
        check_app_reads(&path, &model, 1, &format!("{ctx}: refused"));
        close_with_the_application(&path);
        let pack_before = std::fs::read(pack(&path)).unwrap();
        let inode = pack_inode(&path);
        let ended = match run_gc_until(&path, at) {
            Ended::Exited(out) => {
                let done = gc_report(&out, &ctx);
                assert_eq!(done["marked"]["blobs"], 2, "{ctx}: {done}");
                format!("exited, rewrite {}", done["rewrite"]["outcome"])
            }
            Ended::Killed { temp, renamed } => {
                killed_mid_rewrite += u64::from(temp && !renamed);
                format!("killed (temp {temp}, renamed {renamed})")
            }
        };
        eprintln!("{ctx}: {ended}");
        let v = verify(&path, true, &ctx);
        assert_eq!(v.referenced, 2, "{ctx}: {v:?}");
        if pack_inode(&path) == inode {
            let now = std::fs::read(pack(&path)).unwrap();
            assert!(
                pack_before.starts_with(&now),
                "{ctx}: the pack was not replaced, yet its bytes changed"
            );
        } else {
            assert_eq!(v.bound, 2, "{ctx}: replaced pack {v:?}");
        }
        check_app_reads(&path, &model, 0, &ctx);

        let again = gc_ok(&path, &ctx);
        assert_eq!(again["marked"]["blobs"], 2, "{ctx}: rerun {again}");
        assert_eq!(again["missing"], serde_json::json!([]), "{ctx}: {again}");
        assert!(temp_files(&path).is_empty(), "{ctx}: temporary files left");
        let after = verify(&path, true, &ctx);
        assert_eq!((after.referenced, after.bound), (2, 2), "{ctx}: {after:?}");
        assert_eq!(after.orphan_chunks, 0, "{ctx}: {after:?}");
        check_app_reads(&path, &model, 0, &ctx);
    }
    assert!(
        killed_mid_rewrite > 0,
        "seed {seed}: no kill landed inside a rewrite"
    );
}
// ---------------------------------------------------------------------------------------------------------------
// 2. Reader processes
// ---------------------------------------------------------------------------------------------------------------

/// Puts `r1`..`r4`, each with its blob (`reader_bytes`), and commits; then, when `orphan`, deletes `r2`..`r4` and
/// commits again.
fn reader_scenario(path: &Path, orphan: bool) {
    let mut db = BlobDatabase::open(path, DatabaseOptions::default()).unwrap();
    for n in 1..=4 {
        let id = format!("r{n}");
        let bytes = reader_bytes(&id);
        db.put(
            COLLECTION,
            &Document::new(&id),
            Blob::from_reader(&bytes[..]),
            Durability::Fsync,
        )
        .unwrap();
    }
    db.commit().unwrap();
    if orphan {
        for id in ["r2", "r3", "r4"] {
            db.log_mut()
                .delete(COLLECTION, id, Durability::Fsync)
                .unwrap();
        }
        db.release_durable();
        db.commit().unwrap();
    }
}

/// Deletes `ids` (`Fsync`) in a writer opened for it, and commits: puts every reader behind.
fn delete_and_commit(path: &Path, ids: &[&str]) {
    let mut db = BlobDatabase::open(path, DatabaseOptions::default()).unwrap();
    for id in ids {
        db.log_mut()
            .delete(COLLECTION, id, Durability::Fsync)
            .unwrap();
    }
    db.release_durable();
    db.commit().unwrap();
}

/// A reader's report `<word> <seq> docs=<n> bad=<what>`: its seq and document count, with nothing bad.
fn read_ok(line: &str, word: &str, ctx: &str) -> (u64, u64) {
    let rest = line
        .strip_prefix(word)
        .and_then(|r| r.strip_prefix(' '))
        .unwrap_or_else(|| panic!("{ctx}: {line}"));
    let mut words = rest.split(' ');
    let seq = words.next().unwrap().parse().unwrap();
    let docs = words
        .next()
        .and_then(|w| w.strip_prefix("docs="))
        .unwrap()
        .parse()
        .unwrap();
    assert_eq!(words.next(), Some("bad="), "{ctx}: {line}");
    (seq, docs)
}

/// The lease files in the leases directory of the database at `path`.
fn lease_files(path: &Path) -> BTreeSet<PathBuf> {
    match std::fs::read_dir(path.with_extension("persia.blobs.leases")) {
        Ok(entries) => entries.map(|e| e.unwrap().path()).collect(),
        Err(_) => BTreeSet::new(),
    }
}

/// Puts document `id` with its blob (`reader_bytes`, `Fsync`) in a writer opened for it and commits: returns the seq.
fn put_and_commit(path: &Path, id: &str) -> u64 {
    let mut db = BlobDatabase::open(path, DatabaseOptions::default()).unwrap();
    let bytes = reader_bytes(id);
    db.put(
        COLLECTION,
        &Document::new(id),
        Blob::from_reader(&bytes[..]),
        Durability::Fsync,
    )
    .unwrap();
    db.commit().unwrap()
}

/// The reader counts of a `persia gc` report: `(live, current, behind, opening + ahead + unreadable, stale_removed,
/// oldest_seq)`.
fn readers(report: &Json) -> (u64, u64, u64, u64, u64, Option<u64>) {
    let r = &report["readers"];
    let n = |k: &str| {
        r[k].as_u64()
            .unwrap_or_else(|| panic!("readers.{k}: {report}"))
    };
    (
        n("live"),
        n("current"),
        n("behind"),
        n("opening") + n("ahead") + n("unreadable"),
        n("stale_removed"),
        r["oldest_seq"].as_u64(),
    )
}

/// A reader process opened before the last commit is behind: `persia gc` marks, but deletes and rewrites nothing, the
/// pack is byte-identical, the report counts it behind, and the reader still reads the blobs of the documents the
/// writer deleted. Once it refreshes (current), the next run sweeps and rewrites; the reader reads its blobs on after
/// the rewrite, and again after a refresh, which reopens the replaced pack.
#[test]
fn a_reader_process_behind_the_committed_seq_holds_persia_gc_back_until_it_refreshes() {
    if child_env().is_some() {
        return;
    }
    let _serial = serial();
    let dir = KeptOnFailure::new();
    if !locks_judged(dir.path()) {
        return;
    }
    let path = create(dir.path());
    reader_scenario(&path, false);
    let mut reader = ChildIo::spawn("reader", &path, 0, "r", 0);
    let ready = reader.expect("reader ready");
    let opened: u64 = ready.strip_prefix("ready ").unwrap().parse().unwrap();
    delete_and_commit(&path, &["r2", "r3", "r4"]);
    let committed = ReadOnlyDatabase::open(&path, &DatabaseOptions::default().registry)
        .unwrap()
        .seq();
    assert!(committed > opened);
    let before = std::fs::read(pack(&path)).unwrap();

    let held = gc_ok(&path, "behind");
    assert_eq!(held["held_back"], true, "{held}");
    assert_eq!(readers(&held), (1, 0, 1, 0, 0, Some(opened)), "{held}");
    assert_eq!(held["marked"]["blobs"], 1, "the mark ran: {held}");
    assert_eq!(
        held["deleted"],
        serde_json::json!({"blobs": 0, "uploads": 0, "chunks": 0}),
        "{held}"
    );
    assert_eq!(held["rewrite"]["outcome"], "not_run", "{held}");
    assert_eq!(held["pack"]["bytes_before"], before.len(), "{held}");
    assert_eq!(held["pack"]["bytes_after"], before.len(), "{held}");
    assert!(
        std::fs::read(pack(&path)).unwrap() == before,
        "the pack is untouched"
    );
    let text = persia(&["gc", arg(&path)]);
    let text = String::from_utf8(text.stdout).unwrap();
    assert!(
        text.contains("sweep             held back by reader leases: nothing deleted\n"),
        "{text}"
    );
    assert!(
        text.contains("readers           1 live: 0 current, 0 opening, 1 behind"),
        "{text}"
    );
    // The reader still shows, and reads, the documents the writer deleted.
    reader.send("read");
    assert_eq!(
        read_ok(&reader.expect("read"), "read", "behind"),
        (opened, 4)
    );
    let v = verify(&path, false, "behind");
    assert_eq!((v.referenced, v.bound), (1, 4), "{v:?}");

    reader.send("refresh");
    assert_eq!(
        read_ok(&reader.expect("refresh"), "refreshed", "refresh"),
        (committed, 1)
    );
    let swept = gc_ok(&path, "current");
    assert_eq!(swept["held_back"], false, "{swept}");
    assert_eq!(readers(&swept), (1, 1, 0, 0, 0, Some(committed)), "{swept}");
    assert_eq!(swept["deleted"]["blobs"], 3, "{swept}");
    assert_eq!(swept["rewrite"]["outcome"], "done", "{swept}");
    assert!(
        swept["pack"]["bytes_after"].as_u64().unwrap() < before.len() as u64 / 2,
        "{swept}"
    );
    reader.send("read");
    assert_eq!(
        read_ok(&reader.expect("read after"), "read", "after the rewrite"),
        (committed, 1)
    );
    reader.send("refresh");
    assert_eq!(
        read_ok(
            &reader.expect("refresh after"),
            "refreshed",
            "refresh after the rewrite"
        ),
        (committed, 1)
    );
    let v = verify(&path, true, "after");
    assert_eq!((v.referenced, v.bound, v.orphan_chunks), (1, 1, 0), "{v:?}");
    assert_eq!(lease_files(&path).len(), 1, "the reader's lease");
    reader.finish();
    assert!(
        lease_files(&path).is_empty(),
        "a dropped reader removes its lease"
    );
}

/// A reader process at exactly the committed seq lets `persia gc` sweep and rewrite; it reads its blobs on after the
/// rewrite (it keeps the old pack file) and after a refresh (which reopens the new one), and its lease is not taken
/// for stale. A commit puts it behind (held back) until it refreshes; then a run with nothing dead rewrites nothing.
/// Once the reader is killed, its lease is stale and the next run removes it.
#[test]
fn a_reader_process_at_the_committed_seq_lets_persia_gc_sweep_and_reads_on_after_the_rewrite() {
    if child_env().is_some() {
        return;
    }
    let _serial = serial();
    let dir = KeptOnFailure::new();
    if !locks_judged(dir.path()) {
        return;
    }
    let path = create(dir.path());
    reader_scenario(&path, true);
    let mut reader = ChildIo::spawn("reader", &path, 0, "r", 0);
    let ready = reader.expect("reader ready");
    let opened: u64 = ready.strip_prefix("ready ").unwrap().parse().unwrap();
    let before = std::fs::metadata(pack(&path)).unwrap().len();

    let swept = gc_ok(&path, "current");
    assert_eq!(swept["held_back"], false, "{swept}");
    assert_eq!(readers(&swept), (1, 1, 0, 0, 0, Some(opened)), "{swept}");
    assert_eq!(swept["deleted"]["blobs"], 3, "{swept}");
    assert_eq!(swept["rewrite"]["outcome"], "done", "{swept}");
    assert!(
        swept["pack"]["bytes_after"].as_u64().unwrap() < before / 2,
        "{swept}"
    );
    reader.send("read");
    assert_eq!(
        read_ok(&reader.expect("read"), "read", "after the rewrite"),
        (opened, 1)
    );
    reader.send("refresh");
    assert_eq!(
        read_ok(&reader.expect("refresh"), "refreshed", "refresh"),
        (opened, 1)
    );
    assert_eq!(lease_files(&path).len(), 1, "the live lease stays");

    // A commit puts the reader behind; once it refreshed, nothing is dead.
    let committed = put_and_commit(&path, "r5");
    let held = gc_ok(&path, "behind");
    assert_eq!(held["held_back"], true, "{held}");
    assert_eq!(readers(&held), (1, 0, 1, 0, 0, Some(opened)), "{held}");
    reader.send("refresh");
    assert_eq!(
        read_ok(&reader.expect("refresh 2"), "refreshed", "refresh 2"),
        (committed, 2)
    );
    let idle = gc_ok(&path, "nothing dead");
    assert_eq!(idle["held_back"], false, "{idle}");
    assert_eq!(readers(&idle), (1, 1, 0, 0, 0, Some(committed)), "{idle}");
    assert_eq!(idle["deleted"]["blobs"], 0, "{idle}");
    assert_eq!(idle["rewrite"]["outcome"], "below_ratio", "{idle}");
    reader.send("read");
    assert_eq!(
        read_ok(&reader.expect("read 2"), "read", "read 2"),
        (committed, 2)
    );

    // A killed reader leaves a stale lease, which the next run removes.
    reader.kill();
    assert_eq!(
        lease_files(&path).len(),
        1,
        "the killed reader's lease file"
    );
    let stale = gc_ok(&path, "stale");
    assert_eq!(stale["held_back"], false, "{stale}");
    assert_eq!(readers(&stale), (0, 0, 0, 0, 1, None), "{stale}");
    assert!(lease_files(&path).is_empty(), "the stale lease is removed");
    let v = verify(&path, true, "end");
    assert_eq!((v.referenced, v.bound, v.orphan_chunks), (2, 2, 0), "{v:?}");
}

// ---------------------------------------------------------------------------------------------------------------
// 3. Writer processes
// ---------------------------------------------------------------------------------------------------------------

/// Every regular file under `dir` (the leases directory's included) and its bytes.
fn files(dir: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut out = BTreeMap::new();
    let mut todo = vec![dir.to_owned()];
    while let Some(d) = todo.pop() {
        for entry in std::fs::read_dir(&d).unwrap() {
            let entry = entry.unwrap();
            let kind = entry.file_type().unwrap();
            if kind.is_dir() {
                todo.push(entry.path());
            } else if kind.is_file() {
                out.insert(entry.path(), std::fs::read(entry.path()).unwrap());
            }
        }
    }
    out
}

/// A `persia gc` that must fail because a writer holds the database: status 1, nothing on stdout, and the message.
fn gc_locked_out(path: &Path, ctx: &str) {
    for json in [false, true] {
        let mut args = vec!["gc", arg(path)];
        if json {
            args.push("--json");
        }
        let out = persia(&args);
        let err = String::from_utf8_lossy(&out.stderr);
        assert_eq!(out.status.code(), Some(1), "{ctx}: {err}");
        assert_eq!(out.stdout, b"", "{ctx}");
        assert!(
            err.contains("is open by a writer; collect it once that is closed"),
            "{ctx}: {err}"
        );
    }
}

/// While a writer process holds the database, `persia gc` (text and `--json`) exits 1 and changes no byte of any
/// file; once the writer exits, it collects.
#[test]
fn persia_gc_exits_1_and_changes_nothing_while_a_writer_process_holds_the_database() {
    if child_env().is_some() {
        return;
    }
    let _serial = serial();
    let dir = KeptOnFailure::new();
    let path = create(dir.path());
    reader_scenario(&path, true);
    let holder = ChildIo::spawn("holder", &path, 0, "w", 0);
    assert_eq!(holder.expect("holder"), "opened");
    let before = files(dir.path());
    gc_locked_out(&path, "writer process");
    assert!(files(dir.path()) == before, "no file changed");
    holder.finish();
    let done = gc_ok(&path, "after the writer");
    assert_eq!(done["deleted"]["blobs"], 3, "{done}");
    assert_eq!(done["rewrite"]["outcome"], "done", "{done}");
}

/// Kills a `persia gc` child left running (or stopped) by a failed assertion, so no process outlives the test.
struct Reaped(Option<Child>);

impl Drop for Reaped {
    fn drop(&mut self) {
        if let Some(child) = self.0.as_mut() {
            let _ = child.kill(); // Cleanup on a failure path: the child may have exited already.
            let _ = child.wait();
        }
    }
}

/// Whether the process `pid` is stopped, as far as the system says: on Linux its `/proc/<pid>/stat` state is `T` (or
/// `t`); elsewhere `None` (unknown).
fn is_stopped(pid: u32) -> Option<bool> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // `pid (comm) state ...`: the state follows the last `)` (the command name may hold one).
    let state = stat.rsplit_once(')')?.1.split_whitespace().next()?;
    Some(matches!(state, "T" | "t"))
}

/// How many times [`a_writer_process_and_a_second_persia_gc_fail_while_a_stopped_persia_gc_holds_the_database`]
/// rebuilds and retries when its `SIGSTOP` lands too late (after the rename, or after the exit).
const STOP_ATTEMPTS: usize = 5;

/// A `persia gc` stopped (`SIGSTOP`) once its rewrite's temporary file appears holds both writer locks: a writer
/// process's open fails on the container's lock, a second `persia gc` exits 1, and no file changes meanwhile. Resumed
/// (`SIGCONT`), the first run completes: the orphans deleted, the referenced blob intact.
///
/// The signal is sent by the `kill` utility (no `libc` here), so it can land after the rename, or after the exit. Such
/// an attempt is a miss, detected (the child exited, or the temporary file is gone once it is stopped), resumed, reaped
/// and retried on a new database, up to [`STOP_ATTEMPTS`] times; a caught attempt is checked in full.
#[test]
fn a_writer_process_and_a_second_persia_gc_fail_while_a_stopped_persia_gc_holds_the_database() {
    if child_env().is_some() {
        return;
    }
    let _serial = serial();
    for attempt in 1..=STOP_ATTEMPTS {
        if stopped_mid_rewrite(attempt) {
            return;
        }
        eprintln!(
            "attempt {attempt}: SIGSTOP landed after the rewrite; retrying on a new database"
        );
    }
    panic!("no attempt in {STOP_ATTEMPTS} stopped persia gc during its rewrite");
}

/// One attempt of the stopped-`persia gc` test: `false` when the stop missed the rewrite (nothing checked), `true` once
/// a caught attempt passed every check.
fn stopped_mid_rewrite(attempt: usize) -> bool {
    let dir = KeptOnFailure::new();
    let path = create(dir.path());
    // One kept blob of about six chunks and three orphans of about three each (60% of the frames dead, so the pack is
    // rewritten): a rewrite that copies and syncs 24 MiB, a wide window for the stop.
    let mut model = Model::new();
    {
        let mut db = BlobDatabase::open(&path, DatabaseOptions::default()).unwrap();
        put!(db, model, "f1", 6 * CHUNK + 1, 1, Durability::Fsync);
        for n in 2..=4_u64 {
            put!(
                db,
                model,
                &format!("f{n}"),
                3 * CHUNK + n,
                n,
                Durability::Fsync
            );
        }
        db.commit().unwrap();
        for n in 2..=4 {
            delete!(db, model, &format!("f{n}"), Durability::Fsync);
        }
        db.commit().unwrap();
    }
    let mut gc = Reaped(Some(spawn_gc(&path)));
    // Poll (no sleep) until the rewrite's temporary file is listed. A poll takes microseconds.
    loop {
        let child = gc.0.as_mut().unwrap();
        if let Some(status) = child.try_wait().unwrap() {
            // It finished before a poll saw its temporary file: a miss, but a run that succeeded.
            gc.0 = None;
            assert!(
                status.success(),
                "attempt {attempt}: the missed persia gc failed: {status}"
            );
            return false;
        }
        if !temp_files(&path).is_empty() {
            break;
        }
    }
    let pid = gc.0.as_ref().unwrap().id();
    signal(pid, "-STOP");
    // Wait (no sleep) until the system shows it stopped, where it can tell; it may also have exited meanwhile.
    loop {
        if let Some(status) = gc.0.as_mut().unwrap().try_wait().unwrap() {
            // It exited before the stop took: a miss, but a run that succeeded.
            gc.0 = None;
            assert!(
                status.success(),
                "attempt {attempt}: the missed persia gc failed: {status}"
            );
            return false;
        }
        if is_stopped(pid) != Some(false) {
            break;
        }
        std::thread::yield_now();
    }
    if temp_files(&path).len() != 1 {
        // Stopped after the rename: resume it, let it finish, and try again.
        signal(pid, "-CONT");
        let status = gc.0.take().unwrap().wait().unwrap();
        assert!(
            status.success(),
            "attempt {attempt}: the missed persia gc failed: {status}"
        );
        return false;
    }
    let before = files(dir.path());
    assert_eq!(temp_files(&path).len(), 1, "the rewrite's temporary file");

    let try_writer = ChildIo::spawn("try-writer", &path, 0, "w", 0);
    assert_eq!(try_writer.expect("try-writer"), "locked");
    try_writer.finish();
    gc_locked_out(&path, "beside a stopped persia gc");
    assert!(
        files(dir.path()) == before,
        "no file changed while persia gc was stopped"
    );

    signal(pid, "-CONT");
    let out = gc.0.take().unwrap().wait_with_output().unwrap();
    let done = gc_report(&out, "resumed");
    assert_eq!(done["held_back"], false, "{done}");
    assert_eq!(done["deleted"]["blobs"], 3, "{done}");
    assert_eq!(done["rewrite"]["outcome"], "done", "{done}");
    assert!(
        temp_files(&path).is_empty(),
        "the temporary file was renamed"
    );
    let v = verify(&path, true, "resumed");
    assert_eq!((v.referenced, v.bound, v.orphan_chunks), (1, 1, 0), "{v:?}");
    check_reads(&path, &model, "resumed");
    true
}

// ---------------------------------------------------------------------------------------------------------------
// 4. Soak
// ---------------------------------------------------------------------------------------------------------------

#[derive(Debug, Default)]
struct SoakStats {
    puts: u64,
    replaces: u64,
    deletes: u64,
    commits: u64,
    tails: u64,
    rewrites: u64,
    below_ratio: u64,
    deleted: u64,
}

/// One soak round's writes on `path`: seeded puts, replaces and deletes (`Fsync` or `Async`) and commits, ending
/// durable: with a commit, or with an `Fsync` put that syncs the records before it (an uncommitted tail).
fn soak_round(path: &Path, round: u64, rng: &mut Rng, model: &mut Model, stats: &mut SoakStats) {
    let mut db = BlobDatabase::open(path, DatabaseOptions::default()).unwrap();
    let mut synced = true;
    for op in 0..SOAK_OPS {
        let roll = rng.range(0, 100);
        let (durability, fsync) = if rng.chance(70) {
            (Durability::Fsync, true)
        } else {
            (Durability::Async, false)
        };
        let blob = |rng: &mut Rng| {
            if rng.chance(10) {
                POOL[usize::try_from(rng.range(0, POOL.len() as u64)).unwrap()]
            } else {
                (pick_size(rng, 2), rng.next_u64())
            }
        };
        if roll < 40 || model.is_empty() {
            let (size, cseed) = blob(rng);
            put!(
                db,
                model,
                &format!("d-{round}-{op}"),
                size,
                cseed,
                durability
            );
            stats.puts += 1;
            synced = fsync;
        } else if roll < 62 {
            let id = pick_id(rng, model, "d-").unwrap();
            let (size, cseed) = blob(rng);
            put!(db, model, &id, size, cseed, durability);
            stats.replaces += 1;
            synced = fsync;
        } else if roll < 85 {
            let id = pick_id(rng, model, "d-").unwrap();
            delete!(db, model, &id, durability);
            stats.deletes += 1;
            synced = fsync;
        } else {
            db.commit().unwrap();
            stats.commits += 1;
            synced = true;
        }
    }
    if rng.chance(70) {
        db.commit().unwrap();
        stats.commits += 1;
    } else {
        stats.tails += 1;
        if !synced || rng.chance(50) {
            let (size, cseed) = (pick_size(rng, 0), rng.next_u64());
            put!(
                db,
                model,
                &format!("d-{round}-sync"),
                size,
                cseed,
                Durability::Fsync
            );
            stats.puts += 1;
        }
    }
    drop(db);
}

#[test]
fn seeded_soak_of_puts_deletes_and_replaces_interleaved_with_persia_gc() {
    if child_env().is_some() {
        return;
    }
    let _serial = serial();
    let seed = base_seed(0x5eed_1045_50a6);
    let rounds = env_count("PERSIA_TEST_ROUNDS", SOAK_ROUNDS);
    let started = Instant::now();
    let dir = KeptOnFailure::new();
    let path = create(dir.path());
    let mut rng = Rng(seed);
    let mut model = Model::new();
    let mut stats = SoakStats::default();
    for round in 0..rounds {
        let ctx = format!("seed {seed} round {round}");
        soak_round(&path, round, &mut rng, &mut model, &mut stats);
        let before = verify(&path, false, &format!("{ctx}: before gc"));
        let done = gc_ok(&path, &ctx);
        assert_eq!(done["held_back"], false, "{ctx}: {done}");
        assert_eq!(done["missing"], serde_json::json!([]), "{ctx}: {done}");
        assert_eq!(done["marked"]["blobs"], before.referenced, "{ctx}: {done}");
        assert_eq!(readers(&done).0, 0, "{ctx}: {done}");
        let deep = round % 4 == 3 || round + 1 == rounds;
        let after = verify(&path, deep, &format!("{ctx}: after gc"));
        assert_eq!(after.referenced, before.referenced, "{ctx}");
        match done["rewrite"]["outcome"].as_str().unwrap() {
            "done" => {
                stats.rewrites += 1;
                // No unreferenced manifest survives a rewrite, and `deleted` counts every one the pack had.
                assert_eq!(after.bound, after.referenced, "{ctx}: {after:?}");
                assert_eq!(after.orphan_chunks, 0, "{ctx}: {after:?}");
                assert_eq!(after.indexes, after.bound, "{ctx}: {after:?}");
                assert_eq!(
                    done["deleted"]["blobs"],
                    before.bound - before.referenced,
                    "{ctx}: {done} {before:?}"
                );
                stats.deleted += before.bound - before.referenced;
            }
            "below_ratio" => {
                stats.below_ratio += 1;
                // Below the default ratio nothing is dropped (SPEC §9.3): every manifest stays, the unreferenced too.
                let dead = done["rewrite"]["dead_bytes"].as_u64().unwrap();
                let frames = done["rewrite"]["frame_bytes"].as_u64().unwrap();
                assert!(2 * dead < frames, "{ctx}: {done}");
                assert_eq!(done["deleted"]["blobs"], 0, "{ctx}: {done}");
                assert_eq!(after.bound, before.bound, "{ctx}: {after:?} {before:?}");
            }
            other => panic!("{ctx}: rewrite {other}: {done}"),
        }
        check_reads(&path, &model, &ctx);
    }
    eprintln!(
        "{stats:?}, {} live documents, pack {} KiB, total {:.1?}",
        model.len(),
        std::fs::metadata(pack(&path)).unwrap().len() >> 10,
        started.elapsed()
    );
    assert!(stats.rewrites > 0, "no run rewrote the pack: {stats:?}");
}

// ---------------------------------------------------------------------------------------------------------------
// 6. A registered analyzer and a collection without one (ROADMAP 10.4.7, ADR-0069)
// ---------------------------------------------------------------------------------------------------------------

/// The collection whose `tags` field names the registered `tags@1`, which `persia gc` lacks (its analysis skipped).
const NOTES: &str = "notes";
/// A collection without a registered analyzer: `persia gc`'s open may flush it.
const PLAIN: &str = "plain";

/// The live documents of the two-collection scenarios: `(collection, id)` to the `(size, content seed)` of its blob.
type Docs = BTreeMap<(String, String), (u64, u64)>;

/// `notes`: its `tags` field names `tags@1`; not `strict`, so extra fields pad documents.
fn notes_schema() -> CollectionSchema {
    CollectionSchema::from_json_in(
        r#"{"name": "notes", "strict": false, "fields": {"tags": {"type": "text", "analyzer": "tags"}}}"#,
        &tags_options().registry,
    )
    .unwrap()
}

/// A database at `<dir>/app.persia` with `notes` and `plain` (not `strict` either), committed, and no pack.
fn create_two(dir: &Path) -> PathBuf {
    let path = dir.join("app.persia");
    let mut db = BlobDatabase::create(&path, tags_options()).unwrap();
    db.log_mut().create_collection(notes_schema()).unwrap();
    db.log_mut()
        .create_collection(SchemaBuilder::new(PLAIN).strict(false).build().unwrap())
        .unwrap();
    db.commit().unwrap();
    path
}

/// Document `id` of `collection`. A note's `tags` hold `tag-<id> shared`: with the real analyzer, `shared` finds every
/// note; a note flushed with the stand-in (which emits no token) would not be found.
fn doc_of(collection: &str, id: &str) -> Document {
    let doc = Document::new(id);
    if collection == NOTES {
        let tags = notes_schema().field("tags").unwrap().id();
        doc.with(tags, Value::String(format!("tag-{id} shared")))
    } else {
        doc
    }
}

/// Puts document `$id` of `$collection` with the blob `content(size, cseed)` of `$blob = (size, cseed)` at `$durability`, and records it in
/// `$docs`.
macro_rules! put_two {
    ($db:expr, $docs:expr, $collection:expr, $id:expr, $blob:expr, $durability:expr) => {{
        let (collection, id): (&str, &str) = ($collection, $id);
        let (size, cseed): (u64, u64) = $blob;
        let bytes = content(size, cseed);
        $db.put(
            collection,
            &doc_of(collection, id),
            Blob::from_reader(&bytes[..]),
            $durability,
        )
        .unwrap();
        $docs.insert((collection.to_owned(), id.to_owned()), (size, cseed));
    }};
}

/// The ids `text` finds in `collection` of `snapshot`, analyzed with the application's analyzers, sorted (one page
/// of up to 1000 hits).
fn search_ids(snapshot: &persia_engine::db::Snapshot, collection: &str, text: &str) -> Vec<String> {
    use persia_engine::db::SearchRequest;
    use persia_engine::query::{DefaultFields, QueryCompiler, QueryLimits};
    use persia_engine::search::{Pruning, SearchPlan};
    let registry = tags_options().registry.with_builtins();
    let c = snapshot.collection(collection).unwrap();
    let query = QueryCompiler::new(c.schema(), &registry)
        .unwrap()
        .compile(
            text,
            &DefaultFields::all(c.schema()),
            &QueryLimits::default(),
        )
        .into_query();
    let memtable = c.memtable();
    let plan = SearchPlan::new(&query, c.schema(), &c.search_statistics(&memtable)).unwrap();
    let page = c
        .views(&memtable)
        .unwrap()
        .search(
            &plan,
            &SearchRequest {
                limit: 1000,
                ..SearchRequest::default()
            },
            Pruning::default(),
        )
        .unwrap();
    let mut ids: Vec<String> = page
        .hits
        .iter()
        .map(|h| h.document.id().to_owned())
        .collect();
    ids.sort();
    ids
}

/// What a GC must leave of the `notes` records that are still WAL records: the documents of `notes`' memtable (id
/// and blob id, live or not) and `notes`' segments.
#[derive(Debug, PartialEq, Eq)]
struct NotesWal {
    /// The live documents of the memtable (id, blob id).
    live: Vec<(String, Option<String>)>,
    /// Its documents, live or not: the operations replayed into it.
    doc_count: u32,
    segments: Vec<persia_engine::manifest::SegmentId>,
}

/// The application's read-only open (with `tags@1`) shows exactly `docs` in both collections, each blob read whole and
/// byte-identical, and `shared` finds every note (the real analyzer indexed each, in a segment or in the memtable).
/// Returns the state of `notes`' WAL records.
fn check_two(path: &Path, docs: &Docs, ctx: &str) -> NotesWal {
    use persia_engine::view::SearchView;
    let ro = ReadOnlyBlobDatabase::open(path, &tags_options())
        .unwrap_or_else(|e| panic!("{ctx}: the application's read-only open: {}", chain(&e)));
    let snapshot = ro.database().snapshot();
    for collection in [NOTES, PLAIN] {
        let expected: BTreeSet<String> = docs
            .keys()
            .filter(|(c, _)| c == collection)
            .map(|(_, id)| id.clone())
            .collect();
        assert_eq!(
            live_ids(&snapshot, collection),
            expected,
            "{ctx}: the documents of {collection}"
        );
    }
    let notes: Vec<String> = docs
        .keys()
        .filter(|(c, _)| c == NOTES)
        .map(|(_, id)| id.clone())
        .collect();
    assert_eq!(
        search_ids(&snapshot, NOTES, "shared"),
        notes,
        "{ctx}: the notes the real analyzer indexed"
    );
    for ((collection, id), &(size, cseed)) in docs {
        let doc = snapshot
            .collection(collection)
            .unwrap()
            .get(id)
            .unwrap()
            .unwrap();
        let blob = doc
            .blob_ref()
            .unwrap_or_else(|| panic!("{ctx}: {collection}/{id} has no blob"));
        let mut out = Vec::new();
        ro.get_blob(blob)
            .unwrap_or_else(|e| panic!("{ctx}: get_blob({collection}/{id}): {}", chain(&e)))
            .read_to_end(&mut out)
            .unwrap_or_else(|e| panic!("{ctx}: reading {collection}/{id}'s blob: {}", chain(&e)));
        assert!(
            out == content(size, cseed),
            "{ctx}: {collection}/{id}: blob {} reads back other bytes ({} of {size})",
            blob.blob_id(),
            out.len()
        );
    }
    let c = snapshot.collection(NOTES).unwrap();
    let memtable = c.memtable();
    let live = (0..memtable.doc_count())
        .filter(|&docid| memtable.is_live(docid))
        .map(|docid| {
            let doc = memtable.document(docid).unwrap();
            (
                doc.id().to_owned(),
                doc.blob_ref().map(|b| b.blob_id().to_string()),
            )
        })
        .collect();
    let segments = ro
        .database()
        .manifest()
        .collection(NOTES)
        .unwrap()
        .segments()
        .iter()
        .map(|s| s.id)
        .collect();
    NotesWal {
        live,
        doc_count: memtable.doc_count(),
        segments,
    }
}

#[derive(Debug, Default)]
struct TwoStats {
    puts: u64,
    replaces: u64,
    deletes: u64,
    commits: u64,
    crashes: u64,
    small_memtables: u64,
    cli_runs: u64,
    mark_only_runs: u64,
    mark_only_flushed: u64,
    refused: u64,
    rewrites: u64,
    below_ratio: u64,
    deleted: u64,
    notes_in_wal: u64,
}

/// Operations per application session of the two-collection soak.
const SESSION_OPS: u64 = 24;

/// A random id of `docs` in `collection`, if any.
fn pick_two(rng: &mut Rng, docs: &Docs, collection: &str) -> Option<String> {
    let ids: Vec<&String> = docs
        .keys()
        .filter(|(c, _)| c == collection)
        .map(|(_, id)| id)
        .collect();
    if ids.is_empty() {
        return None;
    }
    let i = usize::try_from(rng.range(0, ids.len() as u64)).unwrap();
    Some(ids[i].clone())
}

/// One application session (the application's analyzers; sometimes a small memtable, so its own writes flush): seeded
/// puts, replacements and deletions with blobs in `notes` and `plain` (`Fsync` or `Buffered`), some commits, and an
/// end that either commits or drops the handle with an unflushed, synced WAL tail (a crash after the last
/// acknowledged sync: nothing on drop commits).
fn app_session(path: &Path, round: u64, rng: &mut Rng, docs: &mut Docs, stats: &mut TwoStats) {
    let mut options = tags_options();
    if rng.chance(30) {
        stats.small_memtables += 1;
        options.policy.flush.memtable_bytes =
            usize::try_from(rng.range(16 << 10, 256 << 10)).unwrap();
    }
    let mut db = BlobDatabase::open(path, options).unwrap();
    let mut synced = true;
    for op in 0..SESSION_OPS {
        let collection = if rng.chance(50) { NOTES } else { PLAIN };
        let (durability, fsync) = if rng.chance(65) {
            (Durability::Fsync, true)
        } else {
            (Durability::Buffered, false)
        };
        let blob = |rng: &mut Rng| {
            if rng.chance(10) {
                POOL[usize::try_from(rng.range(0, POOL.len() as u64)).unwrap()]
            } else {
                (pick_size(rng, 2), rng.next_u64())
            }
        };
        let roll = rng.range(0, 100);
        let existing = pick_two(rng, docs, collection);
        match (roll, existing) {
            (40..62, Some(id)) => {
                put_two!(db, docs, collection, &id, blob(rng), durability);
                stats.replaces += 1;
                synced = fsync;
            }
            (62..88, Some(id)) => {
                db.log_mut().delete(collection, &id, durability).unwrap();
                db.release_durable();
                docs.remove(&(collection.to_owned(), id));
                stats.deletes += 1;
                synced = fsync;
            }
            (93.., _) => {
                db.commit().unwrap();
                stats.commits += 1;
                synced = true;
            }
            _ => {
                let id = format!("{collection}-{round}-{op}");
                put_two!(db, docs, collection, &id, blob(rng), durability);
                stats.puts += 1;
                synced = fsync;
            }
        }
    }
    match rng.range(0, 100) {
        0..35 => {
            db.commit().unwrap();
            stats.commits += 1;
        }
        35..60 => {
            // Committed, then a `plain`-only tail: a replay can flush it, `notes` holding nothing.
            db.commit().unwrap();
            stats.commits += 1;
            stats.crashes += 1;
            for n in 0..rng.range(1, 5) {
                let id = format!("{PLAIN}-{round}-tail{n}");
                put_two!(
                    db,
                    docs,
                    PLAIN,
                    &id,
                    (pick_size(rng, 0), rng.next_u64()),
                    Durability::Fsync
                );
                stats.puts += 1;
            }
        }
        _ => {
            stats.crashes += 1;
            if !synced {
                // An `Fsync` put syncs every record before it (SPEC §8.2.1): the tail is acknowledged whole.
                let collection = if rng.chance(50) { NOTES } else { PLAIN };
                let id = format!("{collection}-{round}-sync");
                put_two!(
                    db,
                    docs,
                    collection,
                    &id,
                    (pick_size(rng, 0), rng.next_u64()),
                    Durability::Fsync
                );
                stats.puts += 1;
            }
        }
    }
    drop(db);
}

/// The sweep and pack checks after a GC that did not hold back: `marked` blobs marked, `deleted` deleted, `rewrote`
/// whether the pack was rewritten, against `persia verify`'s counts before (`before`) and after (`after`).
fn check_swept(
    ctx: &str,
    (marked, deleted, rewrote): (u64, u64, bool),
    before: Verified,
    after: Verified,
    stats: &mut TwoStats,
) {
    assert_eq!(marked, before.referenced, "{ctx}: marked");
    assert_eq!(after.referenced, before.referenced, "{ctx}: referenced");
    if rewrote {
        stats.rewrites += 1;
        assert_eq!(after.bound, after.referenced, "{ctx}: {after:?}");
        assert_eq!(after.orphan_chunks, 0, "{ctx}: {after:?}");
        assert_eq!(
            deleted,
            before.bound - before.referenced,
            "{ctx}: {before:?}"
        );
        stats.deleted += deleted;
    } else {
        stats.below_ratio += 1;
        assert_eq!(deleted, 0, "{ctx}: deleted below the ratio");
        assert_eq!(after.bound, before.bound, "{ctx}: {after:?} {before:?}");
    }
}

/// Whether the WAL from `wal_start` holds a record of `notes` (a pending record, SPEC §8.6): what the application's
/// read-only open replayed into `notes`' memtable (an operation of any kind).
fn notes_pending(path: &Path) -> bool {
    let ro = ReadOnlyDatabase::open(path, &tags_options().registry).unwrap();
    ro.snapshot()
        .collection(NOTES)
        .unwrap()
        .memtable()
        .version()
        > 0
}

/// `persia gc --grace 2h --json` on `path`. While `notes` has a pending record it is refused (ROADMAP 10.4.8: status
/// 1, the container and the pack byte-identical), and the application closes the database; then it must collect:
/// its checks against `persia verify` before it, the container byte-identical (with the default 64 MiB memtable
/// nothing of these small sessions is due, and the handle is closed cleanly: the open writes nothing). Returns whether
/// it was refused first.
fn cli_gc(path: &Path, ctx: &str, stats: &mut TwoStats) -> bool {
    stats.cli_runs += 1;
    let refused = notes_pending(path);
    if refused {
        stats.refused += 1;
        let files = (std::fs::read(path).unwrap(), std::fs::read(pack(path)).ok());
        let out = persia(&["gc", arg(path), "--grace", "2h", "--json"]);
        check_refused(&out, ctx);
        assert!(
            (std::fs::read(path).unwrap(), std::fs::read(pack(path)).ok()) == files,
            "{ctx}: the refused run wrote"
        );
        close_with_the_application(path);
    }
    let before = verify(path, false, &format!("{ctx}: before gc"));
    let container = std::fs::read(path).unwrap();
    let done = gc_report(&persia(&["gc", arg(path), "--grace", "2h", "--json"]), ctx);
    assert_eq!(done["held_back"], false, "{ctx}: {done}");
    assert_eq!(done["missing"], serde_json::json!([]), "{ctx}: {done}");
    assert_eq!(done["grace_secs"], 7200, "{ctx}: {done}");
    assert!(
        std::fs::read(path).unwrap() == container,
        "{ctx}: persia gc's open wrote to the container"
    );
    let after = verify(path, true, &format!("{ctx}: after gc"));
    let rewrote = match done["rewrite"]["outcome"].as_str().unwrap() {
        "done" => true,
        "below_ratio" => false,
        other => panic!("{ctx}: rewrite {other}: {done}"),
    };
    check_swept(
        ctx,
        (
            done["marked"]["blobs"].as_u64().unwrap(),
            done["deleted"]["blobs"].as_u64().unwrap(),
            rewrote,
        ),
        before,
        after,
        stats,
    );
    refused
}

/// The internal API's mark-only open with a small memtable (`memtable_bytes`), so its replay may flush `plain`, and
/// its GC with a 2 h grace. It is refused (`AnalysisSkipped`) exactly when `notes` has a pending record (ROADMAP
/// 10.4.8), writing nothing: counted and followed by [`cli_gc`] (refused too, then collecting once the application has
/// closed the database). Returns whether it was refused.
fn mark_only_gc(path: &Path, memtable_bytes: usize, ctx: &str, stats: &mut TwoStats) -> bool {
    use persia::internal::gc::{GcOptions, Rewrite};
    stats.mark_only_runs += 1;
    let mut options = DatabaseOptions::default();
    options.policy.flush.memtable_bytes = memtable_bytes;
    let seq = ReadOnlyDatabase::open(path, &tags_options().registry)
        .unwrap()
        .seq();
    let pending = notes_pending(path);
    let files = (std::fs::read(path).unwrap(), std::fs::read(pack(path)).ok());
    let db = match BlobDatabase::open_mark_only(path, options) {
        Ok(db) => db,
        Err(Error::Database(e)) if matches!(*e, DatabaseError::AnalysisSkipped { .. }) => {
            assert!(pending, "{ctx}: refused without a pending notes record");
            stats.refused += 1;
            assert_eq!(
                committed_seq(path),
                seq,
                "{ctx}: the refused open committed"
            );
            assert!(
                (std::fs::read(path).unwrap(), std::fs::read(pack(path)).ok()) == files,
                "{ctx}: the refused open wrote"
            );
            eprintln!("{ctx}: the mark-only open was refused ({memtable_bytes} B memtable)");
            let ctx = format!("{ctx}: after the refusal");
            assert!(
                cli_gc(path, &ctx, stats),
                "{ctx}: persia gc was not refused"
            );
            return true;
        }
        Err(e) => panic!("{ctx}: the mark-only open: {}", chain(&e)),
    };
    assert!(!pending, "{ctx}: opened with a pending notes record");
    assert_eq!(db.log().skipped_analysis().len(), 1, "{ctx}");
    // Counted after the open: a replay-time flush it committed drops the WAL puts of what it flushed replaced, so the
    // references may be fewer than before it. `persia verify` opens read-only beside the handle and exits (its lease
    // goes with it) before the GC judges the leases.
    let before = verify(path, false, &format!("{ctx}: after the open"));
    if db.log().seq() > seq {
        stats.mark_only_flushed += 1;
    }
    let report = db
        .gc(&GcOptions {
            grace: std::time::Duration::from_secs(7200),
            // Any dead byte rewrites the pack: the rewrite runs beside a skipped collection more often.
            rewrite_ratio: 0.0,
            ..GcOptions::default()
        })
        .unwrap_or_else(|e| panic!("{ctx}: gc: {}", chain(&e)));
    drop(db);
    assert!(report.missing.is_empty(), "{ctx}: {report:?}");
    assert!(!report.held_by_copy, "{ctx}: {report:?}");
    assert!(
        report.readers.as_ref().is_none_or(|r| !r.held_back),
        "{ctx}: {report:?}"
    );
    let after = verify(path, true, &format!("{ctx}: after gc"));
    let rewrote = matches!(report.sweep.rewrite, Some(Rewrite::Done { .. }));
    check_swept(
        ctx,
        (
            report.marked_blobs as u64,
            report.sweep.blobs_deleted as u64,
            rewrote,
        ),
        before,
        after,
        stats,
    );
    false
}

/// ROADMAP 10.4.7 soak: seeded application sessions on `notes` (a registered analyzer) and `plain`, each followed by a
/// GC on a database whose schema names an analyzer the GC lacks: `persia gc --grace 2h`, or (one run in two) the
/// internal mark-only open with a seeded small memtable, whose replay may flush `plain` or be refused. After every
/// run: no live blob is deleted (every document the sessions acknowledged reads back byte-identical through the
/// application's open, and the report misses none), `verify --deep` passes, `marked` equals the blobs the references
/// name, a rewritten pack holds exactly those, and a GC that ran left the `notes` memtable and segments unchanged;
/// `shared` finds every note, so none was flushed with the stand-in. ROADMAP 10.4.8: a session that leaves a `notes`
/// record in the WAL refuses the GC, writing nothing; the application then closes the database (indexing the records
/// with the real analyzer) and `persia gc` collects.
#[test]
fn seeded_soak_of_application_sessions_with_a_registered_analyzer_interleaved_with_gc() {
    if child_env().is_some() {
        return;
    }
    let _serial = serial();
    let seed = base_seed(0x5eed_1047_50a6);
    let rounds = env_count("PERSIA_TEST_ROUNDS", SOAK_ROUNDS + 2);
    let started = Instant::now();
    let dir = KeptOnFailure::new();
    let path = create_two(dir.path());
    let mut rng = Rng(seed);
    let mut docs = Docs::new();
    let mut stats = TwoStats::default();
    for round in 0..rounds {
        let ctx = format!("seed {seed} round {round}");
        app_session(&path, round, &mut rng, &mut docs, &mut stats);
        let wal = check_two(&path, &docs, &format!("{ctx}: before gc"));
        stats.notes_in_wal += u64::from(wal.doc_count > 0);
        let refused = if round % 2 == 1 {
            // A 1-byte memtable flushes before every record; a seeded one now and then.
            let memtable_bytes = if round % 4 == 1 {
                1
            } else {
                usize::try_from(rng.range(2, 16 << 10)).unwrap()
            };
            mark_only_gc(&path, memtable_bytes, &ctx, &mut stats)
        } else {
            cli_gc(&path, &ctx, &mut stats)
        };
        let after = check_two(&path, &docs, &format!("{ctx}: after gc"));
        if refused {
            assert_eq!(
                after.doc_count, 0,
                "{ctx}: the application's close flushed the notes"
            );
        } else {
            assert_eq!(after, wal, "{ctx}: the notes WAL records and segments");
        }
    }
    eprintln!(
        "{stats:?}, {} live documents, pack {} KiB, total {:.1?}",
        docs.len(),
        std::fs::metadata(pack(&path)).unwrap().len() >> 10,
        started.elapsed()
    );
    assert!(
        stats.rewrites > 0,
        "seed {seed}: no run rewrote the pack: {stats:?}"
    );
    assert!(
        stats.notes_in_wal > 0,
        "seed {seed}: no run had notes WAL records: {stats:?}"
    );
    assert!(
        stats.refused > 0,
        "seed {seed}: no mark-only open was refused: {stats:?}"
    );
}

/// Every live document of `notes` and `plain` that `ro` shows, its blob read whole: `<seq> <collection>/<id>=<hash>`
/// pairs joined by `,`, where `<hash>` is the FNV-1a of the bytes, or `error` (the error's debug form goes to stderr).
fn read_two(ro: &ReadOnlyBlobDatabase) -> String {
    let snapshot = ro.database().snapshot();
    let mut out = Vec::new();
    for collection in [NOTES, PLAIN] {
        let c = snapshot.collection(collection).unwrap();
        for id in live_ids(&snapshot, collection) {
            let doc = c.get(&id).unwrap().unwrap();
            let read = doc.blob_ref().map(|blob| {
                ro.get_blob(blob).map(|mut r| {
                    let mut bytes = Vec::new();
                    r.read_to_end(&mut bytes).map(|_| bytes)
                })
            });
            let hash = match read {
                Some(Ok(Ok(bytes))) => format!("{:016x}", fnv(&bytes)),
                other => {
                    eprintln!("tags-reader: {collection}/{id}: {other:?}");
                    "error".to_owned()
                }
            };
            out.push(format!("{collection}/{id}={hash}"));
        }
    }
    format!("{} {}", ro.database().seq(), out.join(","))
}

/// FNV-1a of `bytes`.
fn fnv(bytes: &[u8]) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325_u64;
    for b in bytes {
        h = (h ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3);
    }
    h
}

/// A reader process of the two-collection database, with the application's analyzers (`tags@1`): opens read-only
/// (taking a reader lease) and reports `ready <seq>`, then per stdin line: `read` reports `read <read_two>`; `refresh`
/// refreshes with a new read-only open and reports `refreshed <read_two>`, or `refresh-error <e>`.
fn tags_reader(path: &Path) {
    let options = tags_options();
    let mut ro = ReadOnlyBlobDatabase::open(path, &options).unwrap();
    assert!(ro.lease().is_some(), "the reader holds a lease");
    report(&format!("ready {}", ro.database().seq()));
    for line in std::io::stdin().lock().lines() {
        let line = line.unwrap();
        match line.as_str() {
            "read" => report(&format!("read {}", read_two(&ro))),
            "refresh" => {
                let reopened = ReadOnlyDatabase::open(path, &options.registry).unwrap();
                match ro.refresh(reopened) {
                    Ok(_) => report(&format!("refreshed {}", read_two(&ro))),
                    Err(e) => report(&format!("refresh-error {e:?}").replace('\n', " ")),
                }
            }
            other => panic!("tags-reader: unknown command {other}"),
        }
    }
}

/// An application process of the two-collection database (`tags@1` registered, the default memtable): opens it
/// read-write and reports `ready <seq>`, then runs one command per stdin line and reports each once it returned:
/// `put <collection> <id> <size> <cseed> <durability>` (with the blob `content(size, cseed)`) and
/// `delete <collection> <id> <durability>` report `ok`, `commit` reports `committed <seq>`. At EOF it drops the handle
/// without a commit and exits. The durabilities are [`durability_word`]'s.
fn tags_app(path: &Path) {
    let mut db = BlobDatabase::open(path, tags_options()).unwrap();
    report(&format!("ready {}", db.log().seq()));
    for line in std::io::stdin().lock().lines() {
        let line = line.unwrap();
        let words: Vec<&str> = line.split(' ').collect();
        match words.as_slice() {
            ["put", collection, id, size, cseed, durability] => {
                let bytes = content(size.parse().unwrap(), cseed.parse().unwrap());
                db.put(
                    collection,
                    &doc_of(collection, id),
                    Blob::from_reader(&bytes[..]),
                    parse_durability(durability),
                )
                .unwrap();
                report("ok");
            }
            ["delete", collection, id, durability] => {
                db.log_mut()
                    .delete(collection, id, parse_durability(durability))
                    .unwrap();
                db.release_durable();
                report("ok");
            }
            ["commit"] => {
                let seq = db.commit().unwrap();
                report(&format!("committed {seq}"));
            }
            _ => panic!("tags-app: unknown command {line}"),
        }
    }
    drop(db);
}

/// The word of `durability` in a `tags-app` command.
fn durability_word(durability: Durability) -> &'static str {
    match durability {
        Durability::Buffered => "buffered",
        Durability::Async => "async",
        Durability::Fsync => "fsync",
    }
}

/// The durability of a `tags-app` command word.
fn parse_durability(word: &str) -> Durability {
    match word {
        "buffered" => Durability::Buffered,
        "async" => Durability::Async,
        "fsync" => Durability::Fsync,
        other => panic!("tags-app: unknown durability {other}"),
    }
}

/// What a `tags-reader` must report for `docs` at `seq`: `<seq> <collection>/<id>=<hash>,...` in its order.
fn expected_read(seq: u64, docs: &Docs) -> String {
    let mut out = Vec::new();
    for collection in [NOTES, PLAIN] {
        for ((c, id), &(size, cseed)) in docs {
            if c == collection {
                out.push(format!("{c}/{id}={:016x}", fnv(&content(size, cseed))));
            }
        }
    }
    format!("{seq} {}", out.join(","))
}

/// The committed seq of the database at `path`.
fn committed_seq(path: &Path) -> u64 {
    ReadOnlyDatabase::open(path, &tags_options().registry)
        .unwrap()
        .seq()
}

/// ROADMAP 10.4.7, ADR-0069 with a reader process: a `tags-reader` (the application's analyzers, so it sees the
/// `notes` WAL records) holds a reader lease beside `persia gc`, which skips `notes`' analyzer. Flipped by ROADMAP
/// 10.4.8, which refuses the run while a `notes` record is in the WAL:
/// - With the WAL-only note `w1` (and the WAL-only `plain` document `pw`) the run is refused: status 1, the container
///   and the pack byte-identical, and the reader reads every blob it shows, the WAL-only ones included.
/// - The application closes the database (its commit): the reader is behind, the sweep is held back, the pack is
///   byte-identical, and the reader still reads the blobs it shows.
/// - Once it refreshes, the lease is current: the sweep runs, the orphans go and the pack is rewritten, and the
///   reader reads every blob it shows, before and after a refresh.
/// - An uncommitted, synced deletion of a committed `plain` document and a replacement of `pw` move no seq and leave
///   no `notes` record: the lease stays current, the sweep runs and deletes nothing the reader shows (the deleted
///   document's blob is still referenced by its segment, `pw`'s old blob by its segment too), and the reader reads
///   all of it.
/// - The application's commit puts the reader behind again; once it refreshes, the sweep takes those two blobs.
#[test]
fn a_reader_process_with_the_application_s_analyzers_beside_persia_gc_skipping_them() {
    if child_env().is_some() {
        return;
    }
    let _serial = serial();
    let dir = KeptOnFailure::new();
    if !locks_judged(dir.path()) {
        return;
    }
    let path = create_two(dir.path());
    let mut docs = Docs::new();
    let small = |n: u64| (1000 + n, n);
    // Sizes that put each sweep that drops blobs over the default rewrite ratio (half the frame bytes dropped).
    let mid = |n: u64| (100 << 10, 300 + n);
    let big = |n: u64| (300 << 10, 100 + n);
    let huge = |n: u64| (600 << 10, 200 + n);
    {
        let mut db = BlobDatabase::open(&path, tags_options()).unwrap();
        for (id, blob) in [
            ("r1", small(1)),
            ("r2", mid(2)),
            ("r3", huge(3)),
            ("r4", huge(4)),
        ] {
            put_two!(db, docs, NOTES, id, blob, Durability::Fsync);
        }
        put_two!(db, docs, PLAIN, "p1", big(5), Durability::Fsync);
        db.commit().unwrap();
        for id in ["r3", "r4"] {
            db.log_mut().delete(NOTES, id, Durability::Fsync).unwrap();
            docs.remove(&(NOTES.to_owned(), id.to_owned()));
        }
        db.release_durable();
        db.commit().unwrap();
        // Logged and synced, never committed: only the WAL references these.
        put_two!(db, docs, NOTES, "w1", mid(6), Durability::Fsync);
        put_two!(db, docs, PLAIN, "pw", small(7), Durability::Fsync);
    }
    let seq = committed_seq(&path);
    let mut reader = ChildIo::spawn("tags-reader", &path, 0, "t", 0);
    assert_eq!(reader.expect("ready"), format!("ready {seq}"));
    reader.send("read");
    assert_eq!(
        reader.expect("read"),
        format!("read {}", expected_read(seq, &docs))
    );

    // 1. `w1` is a pending record of `notes`: refused, nothing written.
    gc_refused(&path, "w1 in the WAL");
    reader.send("read");
    assert_eq!(
        reader.expect("read 1"),
        format!("read {}", expected_read(seq, &docs))
    );

    // 2. The application closes the database: the reader is behind.
    close_with_the_application(&path);
    let closed = committed_seq(&path);
    assert!(closed > seq);
    let pack_before = std::fs::read(pack(&path)).unwrap();
    let held = gc_ok(&path, "behind");
    assert_eq!(held["held_back"], true, "{held}");
    assert_eq!(readers(&held), (1, 0, 1, 0, 0, Some(seq)), "{held}");
    assert_eq!(held["deleted"]["blobs"], 0, "{held}");
    assert!(
        std::fs::read(pack(&path)).unwrap() == pack_before,
        "the pack is untouched"
    );
    reader.send("read");
    assert_eq!(
        reader.expect("read 2"),
        format!("read {}", expected_read(seq, &docs))
    );

    // 3. Refreshed: current, the sweep runs.
    reader.send("refresh");
    assert_eq!(
        reader.expect("refresh 1"),
        format!("refreshed {}", expected_read(closed, &docs))
    );
    let swept = gc_ok(&path, "current");
    assert_eq!(readers(&swept), (1, 1, 0, 0, 0, Some(closed)), "{swept}");
    // r1, r2, w1, p1, pw.
    assert_eq!(swept["marked"]["blobs"], 5, "{swept}");
    assert_eq!(swept["deleted"]["blobs"], 2, "{swept}");
    assert_eq!(swept["rewrite"]["outcome"], "done", "{swept}");
    reader.send("read");
    assert_eq!(
        reader.expect("read 3"),
        format!("read {}", expected_read(closed, &docs))
    );
    reader.send("refresh");
    assert_eq!(
        reader.expect("refresh 2"),
        format!("refreshed {}", expected_read(closed, &docs))
    );

    // 4. Uncommitted `plain` changes: the seq does not move, the lease stays current, nothing is refused.
    let shown = docs.clone();
    {
        let mut db = BlobDatabase::open(&path, tags_options()).unwrap();
        db.log_mut().delete(PLAIN, "p1", Durability::Fsync).unwrap();
        db.release_durable();
        docs.remove(&(PLAIN.to_owned(), "p1".to_owned()));
        put_two!(db, docs, PLAIN, "pw", small(8), Durability::Fsync);
    }
    assert_eq!(committed_seq(&path), closed);
    let kept = gc_ok(&path, "uncommitted");
    assert_eq!(readers(&kept), (1, 1, 0, 0, 0, Some(closed)), "{kept}");
    assert_eq!(kept["held_back"], false, "{kept}");
    // r1, r2, w1, p1 (its segment version), pw twice (its segment version and its WAL put).
    assert_eq!(kept["marked"]["blobs"], 6, "{kept}");
    assert_eq!(kept["deleted"]["blobs"], 0, "{kept}");
    reader.send("read");
    assert_eq!(
        reader.expect("read 4"),
        format!("read {}", expected_read(closed, &shown))
    );
    let v = verify(&path, true, "uncommitted");
    assert_eq!((v.referenced, v.bound), (6, 6), "{v:?}");

    // 5. The application commits: the reader is behind; once it refreshes, the sweep takes p1's blob and pw's old one.
    {
        let mut db = BlobDatabase::open(&path, tags_options()).unwrap();
        db.commit().unwrap();
    }
    let committed = committed_seq(&path);
    assert!(committed > closed);
    let held = gc_ok(&path, "behind again");
    assert_eq!(held["held_back"], true, "{held}");
    assert_eq!(readers(&held), (1, 0, 1, 0, 0, Some(closed)), "{held}");
    reader.send("read");
    assert_eq!(
        reader.expect("read 5"),
        format!("read {}", expected_read(closed, &shown))
    );
    reader.send("refresh");
    assert_eq!(
        reader.expect("refresh 3"),
        format!("refreshed {}", expected_read(committed, &docs))
    );
    let swept = gc_ok(&path, "refreshed");
    assert_eq!(readers(&swept), (1, 1, 0, 0, 0, Some(committed)), "{swept}");
    assert_eq!(swept["marked"]["blobs"], 4, "{swept}");
    assert_eq!(swept["deleted"]["blobs"], 2, "{swept}");
    assert_eq!(swept["rewrite"]["outcome"], "done", "{swept}");
    reader.send("read");
    assert_eq!(
        reader.expect("read 6"),
        format!("read {}", expected_read(committed, &docs))
    );
    reader.send("refresh");
    assert_eq!(
        reader.expect("refresh 4"),
        format!("refreshed {}", expected_read(committed, &docs))
    );
    reader.finish();
    let v = verify(&path, true, "end");
    assert_eq!((v.referenced, v.bound, v.orphan_chunks), (4, 4, 0), "{v:?}");
    check_two(&path, &docs, "end");
}

/// When the parent kills a `persia gc` whose open flushes a backlog (observed on the file system, never timed).
#[derive(Debug, Clone, Copy)]
enum FlushKill {
    /// Right after the spawn.
    Spawned,
    /// Once the container grew by at least this many bytes (the flush's segment being written).
    Grew(u64),
    /// After this many directory polls.
    Polls(u64),
    /// Not killed.
    Never,
}

/// A database whose WAL, after the last commit, holds a `plain` backlog over the default 64 MiB memtable (18
/// documents of 4 MiB each, an extra stored field, each with a small blob) and then (`notes_tail`) a `notes` record
/// with its blob, or else one more small `plain` document. Without the `notes` record `persia gc`'s replay flushes
/// `plain`; with it, the open's pre-scan refuses the run before the replay (ROADMAP 10.4.8). The pack also holds three
/// orphans (deleted, committed notes: 3 MiB), so a GC that runs rewrites it.
fn flushing_backlog_database(dir: &Path, notes_tail: bool) -> (PathBuf, Docs) {
    let path = create_two(dir);
    let mut options = tags_options();
    options.policy.flush.memtable_bytes = 1 << 30;
    let mut db = BlobDatabase::open(&path, options).unwrap();
    let mut docs = Docs::new();
    put_two!(db, docs, NOTES, "seg", (200 << 10, 1), Durability::Fsync);
    for (n, id) in ["g1", "g2", "g3"].into_iter().enumerate() {
        put_two!(
            db,
            docs,
            NOTES,
            id,
            (1 << 20, 10 + n as u64),
            Durability::Fsync
        );
    }
    db.commit().unwrap();
    for id in ["g1", "g2", "g3"] {
        db.log_mut().delete(NOTES, id, Durability::Fsync).unwrap();
        docs.remove(&(NOTES.to_owned(), id.to_owned()));
    }
    db.release_durable();
    db.commit().unwrap();
    for i in 0..18_u64 {
        let id = format!("big{i:02}");
        let mut doc = doc_of(PLAIN, &id);
        // Letters from seeded bytes: the stored field does not compress away, so the flush's segment is large.
        let pad: String = content(4 << 20, 70 + i)
            .into_iter()
            .map(|b| char::from(b'a' + b % 26))
            .collect();
        doc.insert_extra("pad", Json::String(pad));
        let bytes = content(1000 + i, 50 + i);
        db.put(
            PLAIN,
            &doc,
            Blob::from_reader(&bytes[..]),
            Durability::Buffered,
        )
        .unwrap();
        docs.insert((PLAIN.to_owned(), id), (1000 + i, 50 + i));
    }
    if notes_tail {
        put_two!(db, docs, NOTES, "wal", (100 << 10, 2), Durability::Fsync);
    } else {
        put_two!(db, docs, PLAIN, "tail", (100 << 10, 2), Durability::Fsync);
    }
    drop(db);
    (path, docs)
}

/// Runs `persia gc` on `path` and kills it at `at`, polling in a loop (no sleep) until then: `Err` with its output when it
/// exited first, else `Ok` with whether the container had grown at the kill.
fn run_gc_until_flush(path: &Path, at: FlushKill) -> Result<bool, Output> {
    let initial = std::fs::metadata(path).unwrap().len();
    let mut guard = Reaped(Some(spawn_gc(path)));
    let mut polls = 0_u64;
    loop {
        let child = guard.0.as_mut().unwrap();
        if child.try_wait().unwrap().is_some() {
            return Err(guard.0.take().unwrap().wait_with_output().unwrap());
        }
        let grown = std::fs::metadata(path)
            .unwrap()
            .len()
            .saturating_sub(initial);
        let hit = match at {
            FlushKill::Spawned => true,
            FlushKill::Grew(b) => grown >= b,
            FlushKill::Polls(n) => polls >= n,
            FlushKill::Never => false,
        };
        if hit {
            let mut child = guard.0.take().unwrap();
            child.kill().unwrap(); // SIGKILL; also succeeds on a child that exited but is not reaped yet.
            let out = child.wait_with_output().unwrap();
            if out.status.signal().is_none() {
                return Err(out);
            }
            return Ok(grown > 0);
        }
        polls += 1;
    }
}

/// ROADMAP 10.4.7, candidate 4 with real processes: `persia gc` killed (SIGKILL) while its mark-only open's replay
/// flushes a `plain` backlog over the default memtable (the container growing by the flush's segment), at seeded
/// points the parent observes on the file system. Since ROADMAP 10.4.8 a `notes` record after the backlog refuses the
/// run before the replay (the next test), so this WAL has none: `notes` holds nothing unflushed. After each kill:
/// `verify --deep` passes; the application's open shows every document with its blob byte-identical, and `notes`
/// holds no WAL record; a rerun of `persia gc` completes, marks every referenced blob, misses none, and leaves `notes`
/// as it was; once the application commits, `persia gc` collects and everything reads back.
#[test]
fn kill_9_of_persia_gc_during_its_open_s_replay_time_flush_loses_nothing() {
    if child_env().is_some() {
        return;
    }
    let _serial = serial();
    let seed = base_seed(0x5eed_1047_f1a5);
    let mut rng = Rng(seed);
    let template = KeptOnFailure::new();
    let (source, docs) = flushing_backlog_database(template.path(), false);
    let seq = committed_seq(&source);
    // How much a run that is not killed grows the container (the flush's segment and its commit), on a copy.
    let growth = {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("app.persia");
        std::fs::copy(&source, &path).unwrap();
        std::fs::copy(pack(&source), pack(&path)).unwrap();
        let before = std::fs::metadata(&path).unwrap().len();
        gc_ok(&path, "calibration");
        assert!(committed_seq(&path) > seq, "the open flushed the backlog");
        std::fs::metadata(&path).unwrap().len() - before
    };
    eprintln!("seed {seed}: a run grows the container by {growth} bytes");
    assert!(
        growth > 3 << 20,
        "{growth}: the flush writes a large segment"
    );
    // Each point replays the 72 MiB backlog several times (debug builds are slow at it): the default run takes the
    // two mid-flush kinds and the run that is not killed, `--features slow` every kind.
    let early = FlushKill::Grew(rng.range(1, growth / 2));
    let late = FlushKill::Grew(rng.range(growth / 2, growth));
    let polls = FlushKill::Polls(rng.range(1, 2000));
    let points = if cfg!(feature = "slow") {
        vec![FlushKill::Spawned, early, late, polls, FlushKill::Never]
    } else {
        vec![early, late, FlushKill::Never]
    };
    let mut mid_flush = 0;
    for at in points {
        let ctx = format!("seed {seed} ({at:?})");
        let dir = KeptOnFailure::new();
        let path = dir.path().join("app.persia");
        std::fs::copy(&source, &path).unwrap();
        std::fs::copy(pack(&source), pack(&path)).unwrap();
        let ended = match run_gc_until_flush(&path, at) {
            Err(out) => {
                let done = gc_report(&out, &ctx);
                assert_eq!(done["missing"], serde_json::json!([]), "{ctx}: {done}");
                assert_eq!(done["deleted"]["blobs"], 3, "{ctx}: {done}");
                "exited".to_owned()
            }
            Ok(grown) => {
                let flushed = committed_seq(&path) > seq;
                mid_flush += u64::from(grown && !flushed);
                format!("killed (container grown {grown}, the flush committed {flushed})")
            }
        };
        eprintln!("{ctx}: {ended}");
        let v = verify(&path, true, &ctx);
        assert_eq!(v.referenced, docs.len() as u64, "{ctx}: {v:?}");
        let wal = check_two(&path, &docs, &ctx);
        assert_eq!(
            (wal.live.len(), wal.doc_count),
            (0, 0),
            "{ctx}: notes holds no WAL record"
        );
        let again = gc_ok(&path, &format!("{ctx}: rerun"));
        assert_eq!(again["missing"], serde_json::json!([]), "{ctx}: {again}");
        assert_eq!(again["marked"]["blobs"], docs.len(), "{ctx}: {again}");
        assert!(
            committed_seq(&path) > seq,
            "{ctx}: the rerun's open flushed the backlog"
        );
        assert_eq!(
            check_two(&path, &docs, &format!("{ctx}: rerun")),
            wal,
            "{ctx}: rerun"
        );
        let v = verify(&path, true, &format!("{ctx}: rerun"));
        assert_eq!(
            (v.referenced, v.bound),
            (docs.len() as u64, docs.len() as u64),
            "{ctx}: {v:?}"
        );
        // The application commits (indexing the note with the real analyzer); then GC has nothing to refuse.
        {
            let mut db = BlobDatabase::open(&path, tags_options()).unwrap();
            db.commit().unwrap();
        }
        let wal = check_two(&path, &docs, &format!("{ctx}: committed"));
        assert_eq!(wal.doc_count, 0, "{ctx}: the application flushed the note");
        let done = gc_ok(&path, &format!("{ctx}: after the commit"));
        assert_eq!(done["marked"]["blobs"], docs.len(), "{ctx}: {done}");
        verify(&path, true, &format!("{ctx}: after the commit"));
        check_two(&path, &docs, &format!("{ctx}: end"));
    }
    assert!(
        mid_flush > 0,
        "seed {seed}: no kill landed inside the open's flush"
    );
}

/// The hex blob id document `id` of `collection` references, through the application's read-only open.
fn content_id(path: &Path, collection: &str, id: &str) -> String {
    let ro = ReadOnlyBlobDatabase::open(path, &tags_options()).unwrap();
    let snapshot = ro.database().snapshot();
    let doc = snapshot
        .collection(collection)
        .unwrap()
        .get(id)
        .unwrap()
        .unwrap();
    doc.blob_ref().unwrap().blob_id().to_string()
}

/// When the parent kills a `persia gc` during its open's pre-scan (observed in what it has read, never timed).
#[derive(Debug, Clone, Copy)]
enum ScanKill {
    /// Right after the spawn.
    Spawned,
    /// After this many polls.
    Polls(u64),
    /// Once the process has read at least this many bytes (`rchar` in `/proc/<pid>/io`, so only where
    /// [`reads_reported`]; elsewhere after as many polls as kibibytes).
    Read(u64),
    /// Not killed.
    Never,
}

/// Whether this system says what a process has read ([`bytes_read`] of this one: Linux's `/proc/<pid>/io`; not
/// macOS). `PERSIA_TEST_NO_READ_COUNTS` set forces `false`, to run the poll-based fallback where it would be `true`.
fn reads_reported() -> bool {
    std::env::var_os("PERSIA_TEST_NO_READ_COUNTS").is_none()
        && bytes_read(std::process::id()).is_some()
}

/// The bytes the process `pid` has read so far (`rchar` in `/proc/<pid>/io`), where the system says.
fn bytes_read(pid: u32) -> Option<u64> {
    let io = std::fs::read_to_string(format!("/proc/{pid}/io")).ok()?;
    io.lines()
        .find_map(|line| line.strip_prefix("rchar:"))
        .and_then(|n| n.trim().parse().ok())
}

/// Runs `persia gc` on `path` and kills it at `at`, polling in a loop (no sleep) until then: `Err` with its output when
/// it exited first, else `Ok` with the bytes it had read at the kill, if known. Also returns the most bytes it was
/// seen to have read.
fn run_gc_until_read(path: &Path, at: ScanKill) -> (Result<Option<u64>, Output>, u64) {
    let mut guard = Reaped(Some(spawn_gc(path)));
    let pid = guard.0.as_ref().unwrap().id();
    let (mut polls, mut seen) = (0_u64, 0_u64);
    loop {
        let child = guard.0.as_mut().unwrap();
        if child.try_wait().unwrap().is_some() {
            let out = guard.0.take().unwrap().wait_with_output().unwrap();
            return (Err(out), seen);
        }
        let read = bytes_read(pid);
        seen = seen.max(read.unwrap_or(0));
        let hit = match at {
            ScanKill::Spawned => true,
            ScanKill::Polls(n) => polls >= n,
            ScanKill::Read(bytes) => read.map_or(polls >= bytes >> 10, |r| r >= bytes),
            ScanKill::Never => false,
        };
        if hit {
            let mut child = guard.0.take().unwrap();
            child.kill().unwrap(); // SIGKILL; also succeeds on a child that exited but is not reaped yet.
            let out = child.wait_with_output().unwrap();
            if out.status.signal().is_none() {
                return (Err(out), seen);
            }
            return (Ok(read), seen);
        }
        polls += 1;
    }
}

/// A copy of the container at `source` and its pack in `dir`: the copy's container path.
fn copy_database(source: &Path, dir: &Path) -> PathBuf {
    let path = dir.join("app.persia");
    std::fs::copy(source, &path).unwrap();
    std::fs::copy(pack(source), pack(&path)).unwrap();
    path
}

/// ROADMAP 10.4.8 with real processes: `persia gc` on a database whose WAL holds a `plain` backlog over the default
/// memtable and then a `notes` record (a pending record of a collection whose analyzer the command lacks), killed
/// (SIGKILL) during its open, before or during the pre-scan that refuses it. Where the system says what a process
/// read ([`reads_reported`], Linux), the points are seeded byte counts calibrated inside the pre-scan, and the test
/// fails unless a kill landed there; elsewhere (macOS) they are seeded poll counts, wherever they land, and the
/// output says so. On both, after each kill and after the refused rerun: the container and the pack are
/// byte-identical (the pre-scan writes nothing: no flush of the backlog, no commit), `verify --deep` passes, the
/// application's read-only open shows every document with its blob byte-identical and the `notes` record still a WAL
/// record. Once the application has closed the database, `persia gc` collects the three orphans and everything reads
/// back.
#[test]
fn kill_9_of_persia_gc_during_its_open_s_pre_scan_writes_nothing() {
    if child_env().is_some() {
        return;
    }
    let _serial = serial();
    let seed = base_seed(0x5eed_1048_5ca7);
    let mut rng = Rng(seed);
    let template = KeptOnFailure::new();
    let (source, docs) = flushing_backlog_database(template.path(), true);
    let seq = committed_seq(&source);
    let reports_reads = reads_reported();
    // `(scan_start, scan, total)`: where the pre-scan's reads start, how many it makes, and what a whole run reads.
    let (points, measured) = if reports_reads {
        // What the pre-scan reads: the `WalChunk` frames from `wal_start` on.
        let scan: u64 = {
            let container = persia_storage::container::Container::open(
                &source,
                persia_storage::container::Mode::ReadOnly,
            )
            .unwrap();
            let wal_start = container.superblock().wal_start;
            container
                .frames()
                .iter()
                .filter(|f| {
                    f.kind == persia_format::frame::FrameKind::WalChunk && f.offset >= wal_start
                })
                .map(|f| f.len)
                .sum()
        };
        // What a refused run that is not killed reads, measured on a copy: the container's recovery and the load,
        // then the pre-scan, the last thing the run reads before it exits. So the pre-scan's reads start about `scan`
        // bytes before the end.
        let total = {
            let dir = tempfile::tempdir().unwrap();
            let path = copy_database(&source, dir.path());
            let (ended, most) = run_gc_until_read(&path, ScanKill::Never);
            check_refused(&ended.unwrap_err(), "calibration");
            most
        };
        let scan_start = total.saturating_sub(scan);
        eprintln!(
            "seed {seed}: the file is {} bytes, the WAL chunks {scan}; a refused run read {total}, the pre-scan from \
             about {scan_start}",
            std::fs::metadata(&source).unwrap().len()
        );
        // Each point replays the 72 MiB backlog several times (debug builds are slow at it): the default run takes
        // two points inside the pre-scan (an eighth of it past its estimated start, so not in the recovery's last
        // reads, and before the run's end) and the run that is not killed, `--features slow` also one in the
        // recovery, right after the spawn and after seeded polls.
        assert!(scan > 1 << 20 && scan_start > scan / 2, "{scan} of {total}");
        let early = ScanKill::Read(scan_start + rng.range(scan / 8, scan / 2));
        let late = ScanKill::Read(scan_start + rng.range(scan / 2, scan - scan / 8));
        let points = if cfg!(feature = "slow") {
            vec![
                ScanKill::Spawned,
                ScanKill::Polls(rng.range(1, 2000)),
                ScanKill::Read(rng.range(1, scan_start - scan / 8)),
                early,
                late,
                ScanKill::Never,
            ]
        } else {
            vec![early, late, ScanKill::Never]
        };
        (points, Some((scan_start, scan, total)))
    } else {
        eprintln!(
            "seed {seed}: this system does not say what a process read (no /proc/<pid>/io, or \
             PERSIA_TEST_NO_READ_COUNTS set): kills after seeded polls, wherever they land"
        );
        let points = vec![
            ScanKill::Spawned,
            ScanKill::Polls(rng.range(1, 2000)),
            ScanKill::Polls(rng.range(2000, 50_000)),
            ScanKill::Never,
        ];
        (points, None)
    };
    let mut in_scan = 0;
    for at in points {
        let ctx = format!("seed {seed} ({at:?})");
        let dir = KeptOnFailure::new();
        let path = copy_database(&source, dir.path());
        let files = || {
            (
                std::fs::read(&path).unwrap(),
                std::fs::read(pack(&path)).unwrap(),
            )
        };
        let before = files();
        let ended = match run_gc_until_read(&path, at).0 {
            Err(out) => {
                check_refused(&out, &ctx);
                "exited, refused".to_owned()
            }
            Ok(read) => {
                in_scan += u64::from(measured.is_some_and(|(start, scan, total)| {
                    read.is_some_and(|r| r > start + scan / 16 && r < total)
                }));
                format!("killed after reading {read:?} bytes")
            }
        };
        eprintln!("{ctx}: {ended}");
        assert!(
            files() == before,
            "{ctx}: the run wrote to the container or the pack"
        );
        assert_eq!(committed_seq(&path), seq, "{ctx}: no commit");
        let v = verify(&path, true, &ctx);
        assert_eq!(v.referenced, docs.len() as u64, "{ctx}: {v:?}");
        let wal = check_two(&path, &docs, &ctx);
        assert_eq!(
            wal.live,
            [("wal".to_owned(), Some(content_id(&path, NOTES, "wal")))],
            "{ctx}: the notes record is a WAL record"
        );
        gc_refused(&path, &format!("{ctx}: rerun"));
        assert!(files() == before, "{ctx}: the rerun wrote");

        close_with_the_application(&path);
        let wal = check_two(&path, &docs, &format!("{ctx}: closed"));
        assert_eq!(wal.doc_count, 0, "{ctx}: the application flushed the note");
        let done = gc_ok(&path, &format!("{ctx}: after the close"));
        assert_eq!(done["missing"], serde_json::json!([]), "{ctx}: {done}");
        assert_eq!(done["marked"]["blobs"], docs.len(), "{ctx}: {done}");
        assert_eq!(done["deleted"]["blobs"], 3, "{ctx}: {done}");
        verify(&path, true, &format!("{ctx}: after the close"));
        check_two(&path, &docs, &format!("{ctx}: end"));
    }
    // Where the system does not say what a process read, the kills land after polls instead, wherever they fall.
    if reports_reads {
        assert!(in_scan > 0, "seed {seed}: no kill landed in the pre-scan");
    }
}

// ---------------------------------------------------------------------------------------------------------------
// 7. Application processes killed beside persia gc and persia compact (ROADMAP 10.4.8)
// ---------------------------------------------------------------------------------------------------------------

#[cfg(not(feature = "slow"))]
const PROC_SOAK_ROUNDS: u64 = 6;
#[cfg(feature = "slow")]
const PROC_SOAK_ROUNDS: u64 = 96;

/// Operations per application process of the process soak (before its end).
const PROC_SESSION_OPS: u64 = 20;

/// One operation of an application process (a `tags-app` child), as the parent sends it.
#[derive(Debug, Clone)]
enum AppOp {
    Put {
        collection: &'static str,
        id: String,
        blob: (u64, u64),
        durability: Durability,
    },
    Delete {
        collection: &'static str,
        id: String,
        durability: Durability,
    },
    Commit,
}

impl AppOp {
    /// Its `tags-app` command line.
    fn line(&self) -> String {
        match self {
            Self::Put {
                collection,
                id,
                blob: (size, cseed),
                durability,
            } => format!(
                "put {collection} {id} {size} {cseed} {}",
                durability_word(*durability)
            ),
            Self::Delete {
                collection,
                id,
                durability,
            } => format!("delete {collection} {id} {}", durability_word(*durability)),
            Self::Commit => "commit".to_owned(),
        }
    }

    /// Whether, once it returned, it and every record logged before it are in the file (SPEC §8.2.1: `Async` and
    /// `Fsync` write the in-memory chunk out, a commit syncs it): a process kill after it loses none of them. A
    /// `Buffered` record stays in the process's memory until then.
    fn writes_out(&self) -> bool {
        match self {
            Self::Put { durability, .. } | Self::Delete { durability, .. } => {
                *durability != Durability::Buffered
            }
            Self::Commit => true,
        }
    }
}

/// What the application's database holds, as the model knows it: the live documents, the operations of each
/// collection logged since the last commit (locally every commit flushes every memtable, SPEC §8.2, so these are
/// exactly the records a replay applies; `notes_ops > 0` is a pending record of `notes`, SPEC §8.6), and the
/// committed seq.
#[derive(Debug, Clone, Default)]
struct AppModel {
    docs: Docs,
    notes_ops: u64,
    plain_ops: u64,
    seq: u64,
}

impl AppModel {
    /// Applies `op` (a commit resets the counts; its seq is the caller's to set).
    fn apply(&mut self, op: &AppOp) {
        let mut count = |collection: &str| {
            if collection == NOTES {
                self.notes_ops += 1;
            } else {
                self.plain_ops += 1;
            }
        };
        match op {
            AppOp::Put {
                collection,
                id,
                blob,
                ..
            } => {
                count(collection);
                self.docs
                    .insert(((*collection).to_owned(), id.clone()), *blob);
            }
            AppOp::Delete { collection, id, .. } => {
                count(collection);
                self.docs.remove(&((*collection).to_owned(), id.clone()));
            }
            AppOp::Commit => {
                self.notes_ops = 0;
                self.plain_ops = 0;
            }
        }
    }

    /// Whether the WAL holds a pending record of `notes`, which refuses `persia gc` and `persia compact` (ROADMAP
    /// 10.4.8).
    fn pending(&self) -> bool {
        self.notes_ops > 0
    }
}

/// The FNV-1a of each `(size, content seed)` blob met so far.
type Hashes = BTreeMap<(u64, u64), u64>;

/// What the application's read-only open (with `tags@1`) shows: its committed seq, the operations replayed into each
/// memtable (its version), and each live document's blob as `(size, FNV-1a of the bytes read)`.
#[derive(Debug, PartialEq, Eq)]
struct Shown {
    seq: u64,
    notes_ops: u64,
    plain_ops: u64,
    docs: BTreeMap<(String, String), (u64, u64)>,
}

/// What the application's read-only open of `path` shows, every blob read whole.
fn shown(path: &Path, ctx: &str) -> Shown {
    let ro = ReadOnlyBlobDatabase::open(path, &tags_options())
        .unwrap_or_else(|e| panic!("{ctx}: the application's read-only open: {}", chain(&e)));
    let snapshot = ro.database().snapshot();
    let mut docs = BTreeMap::new();
    let mut ops = [0; 2];
    for (n, collection) in [NOTES, PLAIN].into_iter().enumerate() {
        let c = snapshot.collection(collection).unwrap();
        ops[n] = c.memtable().version();
        for id in live_ids(&snapshot, collection) {
            let doc = c.get(&id).unwrap().unwrap();
            let blob = doc
                .blob_ref()
                .unwrap_or_else(|| panic!("{ctx}: {collection}/{id} has no blob"));
            let mut bytes = Vec::new();
            ro.get_blob(blob)
                .unwrap_or_else(|e| panic!("{ctx}: get_blob({collection}/{id}): {}", chain(&e)))
                .read_to_end(&mut bytes)
                .unwrap_or_else(|e| {
                    panic!("{ctx}: reading {collection}/{id}'s blob: {}", chain(&e))
                });
            docs.insert((collection.to_owned(), id), (blob.size(), fnv(&bytes)));
        }
    }
    Shown {
        seq: ro.database().seq(),
        notes_ops: ops[0],
        plain_ops: ops[1],
        docs,
    }
}

/// What the application's open must show for `model`.
fn expected_shown(model: &AppModel, hashes: &mut Hashes) -> Shown {
    let docs = model
        .docs
        .iter()
        .map(|(key, &(size, cseed))| {
            let hash = *hashes
                .entry((size, cseed))
                .or_insert_with(|| fnv(&content(size, cseed)));
            (key.clone(), (size, hash))
        })
        .collect();
    Shown {
        seq: model.seq,
        notes_ops: model.notes_ops,
        plain_ops: model.plain_ops,
        docs,
    }
}

/// How `seen` differs from `want`, for a failure message.
fn shown_diff(seen: &Shown, want: &Shown) -> String {
    let mut out = vec![format!(
        "seq {} (want {}), notes ops {} (want {}), plain ops {} (want {})",
        seen.seq, want.seq, seen.notes_ops, want.notes_ops, seen.plain_ops, want.plain_ops
    )];
    for (key, value) in &want.docs {
        match seen.docs.get(key) {
            None => out.push(format!("{key:?} missing")),
            Some(got) if got != value => out.push(format!("{key:?} is {got:?}, want {value:?}")),
            Some(_) => {}
        }
    }
    for key in seen.docs.keys().filter(|k| !want.docs.contains_key(*k)) {
        out.push(format!("{key:?} is a phantom"));
    }
    out.join("; ")
}

/// The application's read-only open of `path` shows exactly `model`: its seq, the records each memtable replays, and
/// every live document with its blob byte-identical.
fn check_shown(path: &Path, model: &AppModel, hashes: &mut Hashes, ctx: &str) {
    let seen = shown(path, ctx);
    let want = expected_shown(model, hashes);
    assert!(
        seen == want,
        "{ctx}: the application's open shows other things: {}",
        shown_diff(&seen, &want)
    );
}

/// Whether the container at `path` holds a commit cut after its Manifest (a Manifest frame after the committed
/// `log_end`, SPEC §8.6), which the next writer's open retires with a commit of its own.
fn cut_commit(path: &Path) -> bool {
    let container =
        persia_storage::container::Container::open(path, persia_storage::container::Mode::ReadOnly)
            .unwrap();
    container
        .uncommitted_frames()
        .iter()
        .any(|f| f.kind == persia_format::frame::FrameKind::Manifest)
}

/// The committed manifest of the container at `path`, read from its active slot and Manifest frame without a replay
/// (an open replays the WAL, which takes seconds on the 72 MiB backlogs of these tests): its seq and the segment ids
/// of each collection.
fn committed_manifest(path: &Path) -> (u64, Vec<Vec<persia_engine::manifest::SegmentId>>) {
    let container =
        persia_storage::container::Container::open(path, persia_storage::container::Mode::ReadOnly)
            .unwrap();
    let superblock = container.superblock();
    let frame = container
        .read_frame(superblock.manifest_off, 64 << 20)
        .unwrap();
    let manifest = persia_engine::manifest::Manifest::decode(&frame.payload).unwrap();
    let segments = [NOTES, PLAIN]
        .into_iter()
        .map(|c| {
            manifest
                .collection(c)
                .unwrap()
                .segments()
                .iter()
                .map(|s| s.id)
                .collect()
        })
        .collect();
    (superblock.seq, segments)
}

/// The committed seq of the container at `path` ([`committed_manifest`]'s, without a replay).
fn container_seq(path: &Path) -> u64 {
    committed_manifest(path).0
}

/// The segment ids of each collection ([`committed_manifest`]'s, without a replay).
fn segment_ids(path: &Path) -> Vec<Vec<persia_engine::manifest::SegmentId>> {
    committed_manifest(path).1
}

/// The seq of a `<word> <seq>` report.
fn seq_of(report: &str, word: &str, ctx: &str) -> u64 {
    report
        .strip_prefix(word)
        .and_then(|rest| rest.strip_prefix(' '))
        .and_then(|seq| seq.parse().ok())
        .unwrap_or_else(|| panic!("{ctx}: expected `{word} <seq>`, got {report:?}"))
}

/// The model after a killed or dropped application process: `durable` with the longest prefix of `uncertain` (the
/// `Buffered` operations acknowledged after the last write-out, then the first unacknowledged one, which may have run)
/// that makes it what the application's open shows (`seen`), and that prefix's length. A commit can only be the last
/// of `uncertain`; it landed only if the seq moved. Fails unless some prefix matches: every acknowledged-durable
/// operation is there, nothing else is, and the log kept its order.
fn resolve(
    durable: &AppModel,
    uncertain: &[AppOp],
    seen: &Shown,
    hashes: &mut Hashes,
    ctx: &str,
) -> (AppModel, usize) {
    let mut candidate = durable.clone();
    let mut matched = None;
    let mut tried = Vec::new();
    for k in 0..=uncertain.len() {
        if k > 0 {
            let op = &uncertain[k - 1];
            candidate.apply(op);
            if matches!(op, AppOp::Commit) {
                if seen.seq <= durable.seq {
                    break;
                }
                candidate.seq = seen.seq;
            }
        }
        let want = expected_shown(&candidate, hashes);
        if want == *seen {
            matched = Some((candidate.clone(), k));
        } else {
            tried.push(format!("prefix {k}: {}", shown_diff(seen, &want)));
        }
    }
    matched.unwrap_or_else(|| {
        panic!(
            "{ctx}: what the application's open shows is no prefix of the unacknowledged operations {uncertain:?}: {}",
            tried.join(" | ")
        )
    })
}

#[derive(Debug, Default)]
struct ProcStats {
    sessions: u64,
    closed: u64,
    dropped: u64,
    kills: u64,
    buffered_lost: u64,
    in_flight_landed: u64,
    cut_commits: u64,
    retired: u64,
    refused_rounds: u64,
    refusals: u64,
    tail_repairs: u64,
    closed_after_refusal: u64,
    carried_pending: u64,
    accepted_rounds: u64,
    accepted_with_plain_wal: u64,
    compactions: u64,
    reader_rounds: u64,
    held_back: u64,
    refreshes: u64,
    /// The sweep counters of [`check_swept`].
    two: TwoStats,
}

/// How an application process of the soak ends.
#[derive(Debug, Clone, Copy)]
enum SessionEnd {
    /// Its last command commits; then it exits.
    Close,
    /// It drops the handle at EOF, without a commit.
    Drop,
    /// SIGKILL once it acknowledged this many commands (all of them sent beforehand, so it is running the next).
    Kill(u64),
}

/// One seeded application process (`tags-app`) on `path`: puts, replacements and deletions with blobs in `notes` and
/// `plain` (or, one session in four, a commit and then `plain` only), at every durability, some commits, ended by
/// [`SessionEnd`]. Its open must find `model.seq` (one more where a cut commit waits to be retired). Afterwards `model`
/// is what the application's open shows, which [`resolve`] checks is the acknowledged operations plus a prefix of the
/// unacknowledged ones.
fn proc_session(
    path: &Path,
    round: u64,
    rng: &mut Rng,
    model: &mut AppModel,
    hashes: &mut Hashes,
    stats: &mut ProcStats,
    ctx: &str,
) {
    stats.sessions += 1;
    let plain_only = rng.chance(25);
    let mut plan = model.clone();
    let mut ops = Vec::new();
    if plain_only {
        plan.apply(&AppOp::Commit);
        ops.push(AppOp::Commit);
    }
    for n in 0..PROC_SESSION_OPS {
        let collection = if plain_only || rng.chance(50) {
            PLAIN
        } else {
            NOTES
        };
        let durability = match rng.range(0, 100) {
            0..40 => Durability::Fsync,
            40..65 => Durability::Async,
            _ => Durability::Buffered,
        };
        let blob = |rng: &mut Rng| {
            if rng.chance(10) {
                POOL[usize::try_from(rng.range(0, POOL.len() as u64)).unwrap()]
            } else {
                (pick_size(rng, 3), rng.next_u64())
            }
        };
        let roll = rng.range(0, 100);
        let existing = pick_two(rng, &plan.docs, collection);
        let op = match (roll, existing) {
            (40..62, Some(id)) => AppOp::Put {
                collection,
                id,
                blob: blob(rng),
                durability,
            },
            (62..85, Some(id)) => AppOp::Delete {
                collection,
                id,
                durability,
            },
            (95.., _) => AppOp::Commit,
            _ => AppOp::Put {
                collection,
                id: format!("{collection}-{round}-{n}"),
                blob: blob(rng),
                durability,
            },
        };
        plan.apply(&op);
        ops.push(op);
    }
    let end = match rng.range(0, 100) {
        0..30 => SessionEnd::Close,
        30..45 => SessionEnd::Drop,
        _ => SessionEnd::Kill(rng.range(0, ops.len() as u64 + 1)),
    };
    if let SessionEnd::Close = end {
        ops.push(AppOp::Commit);
    }
    let cut = cut_commit(path);
    let mut app = ChildIo::spawn("tags-app", path, 0, &format!("app-{round}"), 0);
    let ready = seq_of(&app.expect(ctx), "ready", ctx);
    assert_eq!(
        ready,
        model.seq + u64::from(cut),
        "{ctx}: the application's open commits only to retire a cut commit"
    );
    stats.retired += u64::from(cut);
    model.seq = ready;
    for op in &ops {
        app.send(&op.line());
    }
    let mut reports = Vec::new();
    match end {
        SessionEnd::Kill(k) => {
            for _ in 0..k {
                reports.push(app.expect(ctx));
            }
            reports.extend(app.kill());
            stats.kills += 1;
        }
        SessionEnd::Close | SessionEnd::Drop => {
            reports.extend(app.finish());
            assert_eq!(reports.len(), ops.len(), "{ctx}: {reports:?}");
            if let SessionEnd::Close = end {
                stats.closed += 1;
            } else {
                stats.dropped += 1;
            }
        }
    }
    assert!(reports.len() <= ops.len(), "{ctx}: {reports:?}");
    let mut durable = model.clone();
    let mut uncertain: Vec<AppOp> = Vec::new();
    for (op, report) in ops.iter().zip(&reports) {
        if let AppOp::Commit = op {
            durable.seq = seq_of(report, "committed", ctx);
        } else {
            assert_eq!(report, "ok", "{ctx}: {op:?}");
        }
        uncertain.push(op.clone());
        if op.writes_out() {
            for u in uncertain.drain(..) {
                durable.apply(&u);
            }
        }
    }
    let acked_buffered = uncertain.len();
    let in_flight = ops.get(reports.len()).cloned();
    if let Some(op) = &in_flight {
        uncertain.push(op.clone());
    }
    let seen = shown(path, ctx);
    let (resolved, landed) = resolve(&durable, &uncertain, &seen, hashes, ctx);
    stats.buffered_lost += acked_buffered.saturating_sub(landed) as u64;
    stats.in_flight_landed += u64::from(in_flight.is_some() && landed == uncertain.len());
    if cut_commit(path) {
        assert!(
            matches!(in_flight, Some(AppOp::Commit)) && resolved.seq == durable.seq,
            "{ctx}: a cut commit, yet the kill did not land in a commit ({in_flight:?})"
        );
        stats.cut_commits += 1;
    }
    eprintln!(
        "{ctx}: {end:?} after {} of {} commands, {landed} of {} unacknowledged landed; notes ops {}, plain ops {}",
        reports.len(),
        ops.len(),
        uncertain.len(),
        resolved.notes_ops,
        resolved.plain_ops
    );
    *model = resolved;
}

/// `persia gc --grace 2h --json` on `path`.
fn cli_gc_2h(path: &Path) -> Output {
    persia(&["gc", arg(path), "--grace", "2h", "--json"])
}

/// `persia compact --json` on `path`.
fn cli_compact(path: &Path) -> Output {
    persia(&["compact", arg(path), "--json"])
}

/// The JSON report of a `persia compact` that exited 0.
fn compact_report(out: &Output, ctx: &str) -> Json {
    assert!(
        out.status.success(),
        "{ctx}: persia compact exited {:?}: {}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );
    let text = String::from_utf8(out.stdout.clone()).unwrap();
    assert_eq!(text.lines().count(), 1, "{ctx}: {text}");
    serde_json::from_str(&text).unwrap()
}

/// `runs` refused runs on `path` (ROADMAP 10.4.8), alternating `persia gc --grace 2h` and `persia compact`, the first
/// one `gc_first`: each exits 1 with the hint and no report; the first writes at most the container's tail repair (the
/// container after it is a prefix of the one before), the others nothing; the pack is byte-identical throughout; so
/// the segments of both collections and the committed seq are unchanged. Returns whether the first repaired a tail.
fn refused_runs(path: &Path, gc_first: bool, runs: usize, ctx: &str) -> bool {
    let segments = segment_ids(path);
    let seq = container_seq(path);
    let container = std::fs::read(path).unwrap();
    let pack_bytes = std::fs::read(pack(path)).ok();
    let mut last: Option<Vec<u8>> = None;
    for n in 0..runs {
        let gc = (n % 2 == 0) == gc_first;
        let what = if gc { "gc" } else { "compact" };
        let ctx = format!("{ctx}: refused {what} {n}");
        let out = if gc {
            cli_gc_2h(path)
        } else {
            cli_compact(path)
        };
        check_refused(&out, &ctx);
        let now = std::fs::read(path).unwrap();
        match &last {
            None => assert!(
                container.starts_with(&now),
                "{ctx}: the refused run wrote more than a tail repair ({} to {} bytes)",
                container.len(),
                now.len()
            ),
            Some(prev) => assert!(*prev == now, "{ctx}: a second refused run wrote"),
        }
        assert!(
            std::fs::read(pack(path)).ok() == pack_bytes,
            "{ctx}: the refused run wrote to the pack"
        );
        last = Some(now);
    }
    assert_eq!(segment_ids(path), segments, "{ctx}: the segments");
    assert_eq!(container_seq(path), seq, "{ctx}: the committed seq");
    last.is_some_and(|now| now != container)
}

/// The pack's frames: its bytes from 12288 on (after the header and the two superblock slots, SPEC §9.3).
fn pack_frames(bytes: &[u8]) -> &[u8] {
    bytes.get(12288..).unwrap_or_default()
}

/// An accepted `persia gc --grace 2h` on `path` (no pending `notes` record): it commits only to retire a cut commit,
/// otherwise writes at most a tail repair to the container; the sweep is held back exactly when a reader lease
/// (`reader`, its seq) is behind the committed seq, and then deletes nothing and does not rewrite the pack (its
/// frames a prefix of those before: the pack's open may truncate the chunks a deduplicated or killed put staged after
/// its `log_end`, SPEC §9.3); otherwise it marks exactly the referenced blobs, deletes none while below the rewrite
/// ratio, and a rewritten pack holds exactly the referenced blobs, no orphan chunk. `verify --deep` passes after it.
/// Without a pack (no blob stored yet) there is nothing to collect.
fn gc_accepted(
    path: &Path,
    model: &mut AppModel,
    reader: Option<u64>,
    ctx: &str,
    stats: &mut ProcStats,
) {
    let ctx = format!("{ctx}: gc");
    let cut = cut_commit(path);
    let has_pack = pack(path).exists();
    let before = has_pack.then(|| verify(path, false, &format!("{ctx}: before")));
    let container = std::fs::read(path).unwrap();
    let pack_bytes = std::fs::read(pack(path)).ok();
    let inode = has_pack.then(|| pack_inode(path));
    let done = gc_report(&cli_gc_2h(path), &ctx);
    assert_eq!(done["missing"], serde_json::json!([]), "{ctx}: {done}");
    assert_eq!(done["grace_secs"], 7200, "{ctx}: {done}");
    let seq = container_seq(path);
    assert_eq!(
        seq,
        model.seq + u64::from(cut),
        "{ctx}: its open commits only to retire a cut commit"
    );
    stats.retired += u64::from(cut);
    model.seq = seq;
    if !cut {
        assert!(
            container.starts_with(&std::fs::read(path).unwrap()),
            "{ctx}: its open wrote more than a tail repair to the container"
        );
    }
    let (Some(before), Some(pack_bytes), Some(inode)) = (before, pack_bytes, inode) else {
        assert_eq!(done["deleted"]["blobs"], 0, "{ctx}: {done}");
        let rows = verify_ok(&["--deep"], path, &ctx);
        assert_eq!(row(&rows, "verify"), "ok", "{ctx}");
        return;
    };
    let behind = reader.is_some_and(|s| s < model.seq);
    assert_eq!(
        done["held_back"], behind,
        "{ctx}: reader {reader:?}: {done}"
    );
    let after = verify(path, true, &format!("{ctx}: after"));
    let marked = done["marked"]["blobs"].as_u64().unwrap();
    let deleted = done["deleted"]["blobs"].as_u64().unwrap();
    assert_eq!(marked, before.referenced, "{ctx}: marked: {done}");
    assert_eq!(after.referenced, before.referenced, "{ctx}: referenced");
    if behind {
        stats.held_back += 1;
        assert_eq!(deleted, 0, "{ctx}: {done}");
        let now = std::fs::read(pack(path)).unwrap();
        assert!(
            pack_inode(path) == inode && pack_frames(&pack_bytes).starts_with(pack_frames(&now)),
            "{ctx}: a held-back sweep rewrote the pack, or changed a frame ({} to {} bytes)",
            pack_bytes.len(),
            now.len()
        );
        return;
    }
    match done["rewrite"]["outcome"].as_str().unwrap() {
        "done" => {
            stats.two.rewrites += 1;
            stats.two.deleted += deleted;
            assert_eq!(
                (after.bound, after.orphan_chunks),
                (after.referenced, 0),
                "{ctx}: the rewritten pack: {after:?}"
            );
            // At least every unreferenced blob `persia verify` saw bound (a bind a killed put left cut, which this
            // open committed, is one more).
            assert!(
                deleted >= before.bound - before.referenced,
                "{ctx}: deleted {deleted}: {before:?}"
            );
        }
        "below_ratio" => {
            stats.two.below_ratio += 1;
            assert_eq!(deleted, 0, "{ctx}: deleted below the ratio: {done}");
            assert!(after.bound >= before.bound, "{ctx}: {after:?} {before:?}");
        }
        other => panic!("{ctx}: rewrite {other}: {done}"),
    }
}

/// An accepted `persia compact` on `path`: one commit (and one more to retire a cut commit), `verify --deep` passes.
fn compact_accepted(path: &Path, model: &mut AppModel, ctx: &str, stats: &mut ProcStats) {
    let ctx = format!("{ctx}: compact");
    let cut = cut_commit(path);
    let done = compact_report(&cli_compact(path), &ctx);
    let seq = model.seq + u64::from(cut) + 1;
    assert_eq!(done["seq"], seq, "{ctx}: {done}");
    assert_eq!(container_seq(path), seq, "{ctx}");
    stats.retired += u64::from(cut);
    stats.compactions += 1;
    model.seq = seq;
    if pack(path).exists() {
        verify(path, true, &ctx);
    } else {
        let rows = verify_ok(&["--deep"], path, &ctx);
        assert_eq!(row(&rows, "verify"), "ok", "{ctx}");
    }
}

/// The application, as a process, opens the database at `path` (finding `model.seq`, or one more where it retires a
/// cut commit) and closes it with a commit: what a refusal's hint asks.
fn app_close(path: &Path, model: &mut AppModel, ctx: &str) {
    let cut = cut_commit(path);
    let mut app = ChildIo::spawn("tags-app", path, 0, "close", 0);
    let ready = seq_of(&app.expect(ctx), "ready", ctx);
    assert_eq!(ready, model.seq + u64::from(cut), "{ctx}: the close's open");
    app.send("commit");
    let seq = seq_of(&app.expect(ctx), "committed", ctx);
    app.finish();
    model.apply(&AppOp::Commit);
    model.seq = seq;
}

/// A `tags-reader` process and what it shows: the seq it opened or last refreshed at, and the documents then.
struct ShownReader {
    io: ChildIo,
    seq: u64,
    docs: Docs,
}

impl ShownReader {
    fn spawn(path: &Path, model: &AppModel, ctx: &str) -> Self {
        let io = ChildIo::spawn("tags-reader", path, 0, "soak", 0);
        assert_eq!(io.expect(ctx), format!("ready {}", model.seq), "{ctx}");
        let mut reader = Self {
            io,
            seq: model.seq,
            docs: model.docs.clone(),
        };
        reader.reads(ctx);
        reader
    }

    /// It reads every blob it shows, byte-identical.
    fn reads(&mut self, ctx: &str) {
        self.io.send("read");
        assert_eq!(
            self.io.expect(ctx),
            format!("read {}", expected_read(self.seq, &self.docs)),
            "{ctx}: the reader"
        );
    }

    /// It refreshes to `model` and reads every blob.
    fn refresh(&mut self, model: &AppModel, ctx: &str) {
        self.io.send("refresh");
        assert_eq!(
            self.io.expect(ctx),
            format!("refreshed {}", expected_read(model.seq, &model.docs)),
            "{ctx}: the reader's refresh"
        );
        self.seq = model.seq;
        self.docs = model.docs.clone();
    }
}

/// ROADMAP 10.4.8 soak with real processes. Each round, a seeded application process (`tags-app`: `tags@1`
/// registered, so it indexes `notes`) puts, replaces and deletes documents with blobs in `notes` and `plain`
/// (`Buffered`, `Async` and `Fsync`; some commits; one session in four a commit then `plain` only), and either commits
/// and exits, drops its handle without a commit, or is killed (SIGKILL) once it acknowledged a seeded number of the
/// commands it was sent, so it is running the next. The model ([`AppModel`]) takes every acknowledged operation that
/// was written out (`Async`, `Fsync`, a commit and all before it) and [`resolve`] the longest prefix of the others
/// that the application's open shows: anything else (a lost acknowledged write, a phantom, a reordering) fails.
/// Then, in one round in three or so beside a `tags-reader` process holding a lease:
/// - with a pending `notes` record per the model, `persia gc --grace 2h` and `persia compact` (seeded order, two or
///   three runs) are each refused, writing nothing but a tail repair (the pack byte-identical, the segments and the
///   seq unchanged), the reader reads on, and then (seeded) the application process closes the database, or the
///   records wait for the next session;
/// - without one, both run (seeded order): `persia gc` writes nothing to the container (but a tail repair, or the
///   commit that retires a cut commit), is held back exactly while the reader is behind (deleting nothing, the pack
///   not rewritten), otherwise deletes no live blob (`marked` equal to the references, a rewritten pack holding
///   exactly them); see [`gc_accepted`]; `persia compact` commits once
///   and keeps every WAL record (the replayed counts unchanged); `verify --deep` passes after each; the reader reads
///   on, is behind after the compaction (gc held back), and once it refreshes gc sweeps.
///
/// After every run the application's open shows exactly the model (every acknowledged document and blob,
/// byte-identical), and `shared` finds every note (none was flushed with the stand-in).
#[test]
fn seeded_soak_of_killed_application_processes_with_persia_gc_and_compact() {
    if child_env().is_some() {
        return;
    }
    let _serial = serial();
    let seed = base_seed(0x5eed_1048_50a7);
    let rounds = env_count("PERSIA_TEST_ROUNDS", PROC_SOAK_ROUNDS);
    let started = Instant::now();
    let dir = KeptOnFailure::new();
    let judged = locks_judged(dir.path());
    let path = create_two(dir.path());
    let mut rng = Rng(seed);
    let mut model = AppModel {
        seq: container_seq(&path),
        ..AppModel::default()
    };
    let mut hashes = Hashes::new();
    let mut stats = ProcStats::default();
    for round in 0..rounds {
        let ctx = format!("seed {seed} round {round}");
        proc_session(
            &path,
            round,
            &mut rng,
            &mut model,
            &mut hashes,
            &mut stats,
            &ctx,
        );
        // Drawn on every system, so the schedule is the same where locks cannot be judged; a lease needs the pack.
        let wants_reader = rng.chance(35);
        let mut reader = if judged && wants_reader && pack(&path).exists() {
            stats.reader_rounds += 1;
            Some(ShownReader::spawn(&path, &model, &format!("{ctx}: reader")))
        } else {
            None
        };
        if model.pending() {
            stats.refused_rounds += 1;
            let runs = if rng.chance(30) { 3 } else { 2 };
            let repaired = refused_runs(&path, rng.chance(50), runs, &ctx);
            stats.refusals += runs as u64;
            stats.tail_repairs += u64::from(repaired);
            check_shown(&path, &model, &mut hashes, &format!("{ctx}: refused"));
            if let Some(r) = reader.as_mut() {
                r.reads(&format!("{ctx}: refused"));
            }
            if rng.chance(60) {
                app_close(&path, &mut model, &format!("{ctx}: close"));
                stats.closed_after_refusal += 1;
                check_shown(&path, &model, &mut hashes, &format!("{ctx}: closed"));
            } else {
                stats.carried_pending += 1;
            }
        }
        if !model.pending() {
            stats.accepted_rounds += 1;
            stats.accepted_with_plain_wal += u64::from(model.plain_ops > 0);
            let gc_first = rng.chance(50);
            for gc in [gc_first, !gc_first] {
                if gc {
                    gc_accepted(
                        &path,
                        &mut model,
                        reader.as_ref().map(|r| r.seq),
                        &ctx,
                        &mut stats,
                    );
                } else {
                    compact_accepted(&path, &mut model, &ctx, &mut stats);
                }
                check_shown(&path, &model, &mut hashes, &ctx);
                if let Some(r) = reader.as_mut() {
                    r.reads(&ctx);
                }
            }
            if let Some(r) = reader.as_mut() {
                // The compaction's commit put it behind: the sweep waits for it until it refreshes.
                assert!(r.seq < model.seq, "{ctx}: the reader is behind");
                gc_accepted(&path, &mut model, Some(r.seq), &ctx, &mut stats);
                r.refresh(&model, &format!("{ctx}: refresh"));
                stats.refreshes += 1;
                gc_accepted(&path, &mut model, Some(r.seq), &ctx, &mut stats);
                check_shown(&path, &model, &mut hashes, &ctx);
                r.reads(&ctx);
            }
        }
        if let Some(r) = reader {
            r.io.finish();
        }
        check_two(&path, &model.docs, &format!("{ctx}: end of round"));
    }
    // The application closes the database; then both commands run.
    let ctx = format!("seed {seed} end");
    app_close(&path, &mut model, &ctx);
    gc_accepted(&path, &mut model, None, &ctx, &mut stats);
    compact_accepted(&path, &mut model, &ctx, &mut stats);
    check_shown(&path, &model, &mut hashes, &ctx);
    check_two(&path, &model.docs, &ctx);
    eprintln!(
        "{stats:?}, {} live documents, pack {} KiB, total {:.1?}",
        model.docs.len(),
        std::fs::metadata(pack(&path)).map_or(0, |m| m.len() >> 10),
        started.elapsed()
    );
    assert!(
        stats.kills > 0,
        "seed {seed}: no session was killed: {stats:?}"
    );
    assert!(
        stats.refused_rounds > 0 && stats.accepted_rounds > 0,
        "seed {seed}: a pending notes record never, or always: {stats:?}"
    );
    if judged {
        assert!(
            stats.reader_rounds > 0,
            "seed {seed}: no round had a reader: {stats:?}"
        );
    }
}

/// The length of the file at `path`.
fn file_len(path: &Path) -> u64 {
    std::fs::metadata(path).unwrap().len()
}

/// When the parent kills an application process that opens the database and closes it (observed, never timed).
#[derive(Debug, Clone, Copy)]
enum CloseKill {
    /// Once the container grew by at least this many bytes before the open reported (its replay-time flush).
    Grew(u64),
    /// After this many polls from the spawn, wherever that lands.
    Polls(u64),
    /// Once it reported its open, before it was asked to commit.
    Opened,
    /// After this many polls once it was asked to commit.
    Committing(u64),
    /// Not killed.
    Never,
}

/// Where an application process of [`run_app_close_until`] got.
#[derive(Debug, Default)]
struct AppRun {
    /// The seq its open reported.
    ready: Option<u64>,
    /// The seq its commit reported.
    committed: Option<u64>,
    /// How much the container had grown when its open reported.
    grown_at_ready: Option<u64>,
    /// How much it had grown at the kill, or at the end.
    grown: u64,
    killed: bool,
}

/// Runs a `tags-app` on `path` that opens the database and then commits, polling in a loop (no sleep) and killing it
/// (SIGKILL) at `at`.
fn run_app_close_until(path: &Path, at: CloseKill) -> AppRun {
    let initial = file_len(path);
    let mut app = ChildIo::spawn("tags-app", path, 0, "closer", 0);
    let mut run = AppRun::default();
    let (mut polls, mut asked) = (0_u64, None);
    let record = |run: &mut AppRun, msg: &str, grown: u64| {
        if msg.starts_with("ready ") {
            run.ready = Some(seq_of(msg, "ready", "closer"));
            run.grown_at_ready = Some(grown);
        } else {
            run.committed = Some(seq_of(msg, "committed", "closer"));
        }
    };
    loop {
        let grown = file_len(path).saturating_sub(initial);
        match app.try_recv() {
            Ok(msg) => {
                record(&mut run, &msg, grown);
                if run.committed.is_some() {
                    run.grown = grown;
                    app.finish();
                    return run;
                }
                if !matches!(at, CloseKill::Opened) {
                    app.send("commit");
                    asked = Some(polls);
                }
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {}
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                panic!("the application exited by itself: {run:?}")
            }
        }
        let hit = match at {
            CloseKill::Grew(b) => run.ready.is_none() && grown >= b,
            CloseKill::Polls(n) => polls >= n,
            CloseKill::Opened => run.ready.is_some(),
            CloseKill::Committing(n) => asked.is_some_and(|a| polls - a >= n),
            CloseKill::Never => false,
        };
        if hit {
            run.grown = grown;
            run.killed = true;
            for msg in app.kill() {
                record(&mut run, &msg, grown);
            }
            return run;
        }
        polls += 1;
    }
}

/// ROADMAP 10.4.8, the application's recovery after a refusal, killed. The database of
/// [`flushing_backlog_database`] with its `notes` record after the `plain` backlog: `persia gc` and `persia compact`
/// refuse it, and the application opens it (its replay flushes the backlog in a commit, `notes` waiting) and closes it
/// (a commit that flushes the note). A run that is not killed, on a copy, gives the seqs: `s0` before, `s_open` after
/// the open, `s_close` after the close, and its copy is checked as the point that is not killed. That process is
/// killed (SIGKILL) at seeded points the parent observes: once while the container grows during the open's flush;
/// `--features slow` adds a second mid-flush point, right after the open reported, after polls once its commit was
/// asked, and after seeded polls from the spawn. After each kill (and the run that is not killed) the committed seq is
/// in `s0..=s_close` (at least what the open reported), and per that model (the note is pending until `s_close`):
/// - `verify --deep` passes and the application's read-only open shows every document with its blob byte-identical,
///   the note a WAL record exactly while pending;
/// - while pending, `persia gc` and `persia compact` (seeded order) are refused, writing nothing but a tail repair
///   (the pack byte-identical, the segments and the seq unchanged); otherwise both run;
/// - the application's next open and close lose nothing: then `persia gc` collects the three orphans (if it did not
///   already), marks every document's blob, and `persia compact` and `verify --deep` pass.
#[test]
fn kill_9_of_the_application_s_open_and_close_after_a_refusal_loses_nothing() {
    if child_env().is_some() {
        return;
    }
    let _serial = serial();
    let seed = base_seed(0x5eed_1048_c105);
    let mut rng = Rng(seed);
    let template = KeptOnFailure::new();
    let (source, docs) = flushing_backlog_database(template.path(), true);
    let s0 = container_seq(&source);
    gc_refused(&source, "the source");
    // The run that is not killed calibrates the points, and its copy is then checked as the `Never` point.
    let calibration_dir = KeptOnFailure::new();
    let calibration_path = copy_database(&source, calibration_dir.path());
    let calibration = run_app_close_until(&calibration_path, CloseKill::Never);
    let (Some(s_open), Some(s_close), Some(growth)) = (
        calibration.ready,
        calibration.committed,
        calibration.grown_at_ready,
    ) else {
        panic!("seed {seed}: the calibration run: {calibration:?}");
    };
    eprintln!(
        "seed {seed}: seq {s0}, {s_open} after the open (the container grown by {growth}), {s_close} after the close"
    );
    assert!(
        s_open > s0 && s_close > s_open && growth > 3 << 20,
        "seed {seed}: the open flushes the backlog in a commit, the close commits: {calibration:?}"
    );
    let early = CloseKill::Grew(rng.range(1, growth / 2));
    let late = CloseKill::Grew(rng.range(growth / 2, growth));
    let committing = CloseKill::Committing(rng.range(0, 40));
    let polls = CloseKill::Polls(rng.range(1, 5000));
    // Each point replays the 72 MiB backlog several times (debug builds are slow at it): the default run takes one
    // mid-flush kill and the run that is not killed, `--features slow` every kind.
    let points = if cfg!(feature = "slow") {
        vec![
            CloseKill::Never,
            early,
            late,
            CloseKill::Opened,
            committing,
            polls,
        ]
    } else {
        vec![CloseKill::Never, early]
    };
    let mut calibrated = Some((calibration_dir, calibration_path, calibration));
    let mut mid_flush = 0;
    for at in points {
        let ctx = format!("seed {seed} ({at:?})");
        let (_dir, path, run) = match (at, calibrated.take()) {
            (CloseKill::Never, Some(done)) => done,
            (_, left) => {
                calibrated = left;
                let dir = KeptOnFailure::new();
                let path = copy_database(&source, dir.path());
                let run = run_app_close_until(&path, at);
                (dir, path, run)
            }
        };
        let seq = container_seq(&path);
        eprintln!("{ctx}: {run:?}, seq {seq}");
        assert!(
            (s0..=s_close).contains(&seq) && run.ready.is_none_or(|r| seq >= r),
            "{ctx}: seq {seq} is none of the run's"
        );
        mid_flush += u64::from(run.killed && run.ready.is_none() && run.grown > 0 && seq < s_open);
        let pending = seq < s_close;
        verify(&path, true, &ctx);
        let wal = check_two(&path, &docs, &ctx);
        if pending {
            assert_eq!(
                wal.live,
                [("wal".to_owned(), Some(content_id(&path, NOTES, "wal")))],
                "{ctx}: the note is a WAL record"
            );
            refused_runs(&path, rng.chance(50), 2, &ctx);
            check_two(&path, &docs, &format!("{ctx}: refused"));
        } else {
            assert_eq!(wal.doc_count, 0, "{ctx}: the close flushed the note");
            let done = gc_report(&cli_gc_2h(&path), &format!("{ctx}: gc"));
            assert_eq!(done["missing"], serde_json::json!([]), "{ctx}: {done}");
            assert_eq!(done["deleted"]["blobs"], 3, "{ctx}: {done}");
            compact_report(&cli_compact(&path), &format!("{ctx}: compact"));
        }

        close_with_the_application(&path);
        let wal = check_two(&path, &docs, &format!("{ctx}: closed"));
        assert_eq!(wal.doc_count, 0, "{ctx}: the application flushed the note");
        let done = gc_report(&cli_gc_2h(&path), &format!("{ctx}: after the close"));
        assert_eq!(done["missing"], serde_json::json!([]), "{ctx}: {done}");
        assert_eq!(done["marked"]["blobs"], docs.len(), "{ctx}: {done}");
        assert_eq!(
            done["deleted"]["blobs"],
            if pending { 3 } else { 0 },
            "{ctx}: {done}"
        );
        compact_report(
            &cli_compact(&path),
            &format!("{ctx}: compact after the close"),
        );
        let v = verify(&path, true, &format!("{ctx}: end"));
        assert_eq!(
            (v.referenced, v.bound),
            (docs.len() as u64, docs.len() as u64),
            "{ctx}: {v:?}"
        );
        check_two(&path, &docs, &format!("{ctx}: end"));
    }
    assert!(
        mid_flush > 0,
        "seed {seed}: no kill landed inside the open's flush"
    );
}

/// When the parent kills a `persia compact` (observed on the file system, never timed).
#[derive(Debug, Clone, Copy)]
enum CompactKill {
    /// Right after the spawn.
    Spawned,
    /// After this many polls.
    Polls(u64),
    /// Once the container grew by at least this many bytes (its open's replay-time flush).
    Grew(u64),
    /// Once the compaction's temporary file `<name>.persia.compact.*` is listed.
    TempSeen,
    /// Once it holds at least this many bytes.
    TempBytes(u64),
    /// Once the path names another file (after the rename: the directory sync, the close).
    Replaced,
    /// Not killed.
    Never,
}

/// The compaction's temporary files beside the container (`<name>.persia.compact.*`, SPEC §4.6) and their sizes.
fn compact_temps(path: &Path) -> Vec<(PathBuf, u64)> {
    let mut prefix = path.file_name().unwrap().to_owned();
    prefix.push(".compact.");
    let prefix = prefix.to_str().unwrap().to_owned();
    let mut out = Vec::new();
    for entry in std::fs::read_dir(path.parent().unwrap()).unwrap() {
        let entry = entry.unwrap();
        if entry.file_name().to_str().unwrap().starts_with(&prefix)
            && let Ok(m) = entry.metadata()
        {
            out.push((entry.path(), m.len()));
        }
    }
    out
}

/// Where a killed `persia compact` was: whether the container had grown, a temporary file had been seen, and the
/// path named another file.
#[derive(Debug)]
struct CompactLanded {
    grown: bool,
    temp: bool,
    replaced: bool,
}

/// Runs `persia compact --json` on `path` and kills it at `at`, polling in a loop (no sleep) until then: `Err` with
/// its output when it exited first.
fn run_compact_until(path: &Path, at: CompactKill) -> Result<CompactLanded, Output> {
    let initial = file_len(path);
    let inode = std::fs::metadata(path).unwrap().ino();
    let mut guard = Reaped(Some(
        Command::new(env!("CARGO_BIN_EXE_persia"))
            .args(["compact", arg(path), "--json"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap(),
    ));
    let (mut polls, mut temp) = (0_u64, false);
    loop {
        let child = guard.0.as_mut().unwrap();
        if child.try_wait().unwrap().is_some() {
            return Err(guard.0.take().unwrap().wait_with_output().unwrap());
        }
        let meta = std::fs::metadata(path).unwrap();
        let replaced = meta.ino() != inode;
        let grown = !replaced && meta.len() > initial;
        let temps = compact_temps(path);
        temp |= !temps.is_empty();
        let hit = match at {
            CompactKill::Spawned => true,
            CompactKill::Polls(n) => polls >= n,
            CompactKill::Grew(b) => !replaced && meta.len().saturating_sub(initial) >= b,
            CompactKill::TempSeen => temp,
            CompactKill::TempBytes(b) => temps.iter().any(|&(_, len)| len >= b),
            CompactKill::Replaced => replaced,
            CompactKill::Never => false,
        };
        if hit {
            let mut child = guard.0.take().unwrap();
            child.kill().unwrap(); // SIGKILL; also succeeds on a child that exited but is not reaped yet.
            let out = child.wait_with_output().unwrap();
            if out.status.signal().is_none() {
                return Err(out);
            }
            return Ok(CompactLanded {
                grown,
                temp,
                replaced,
            });
        }
        polls += 1;
    }
}

/// ROADMAP 10.4.8 with real processes, the accepted side: `persia compact` on the database of
/// [`flushing_backlog_database`] without a `notes` record (the pre-scan finds no pending record of a skipped
/// collection, so the open is the writer's: its replay flushes the `plain` backlog in commits (two here: the memtable
/// fills twice, the second time at the last `plain` record), then the compaction
/// rewrites the container and commits once more), killed (SIGKILL) at seeded points the parent observes: while the
/// container grows during the flush and once the compaction's temporary file holds a seeded number of bytes;
/// `--features slow` adds right after the spawn, seeded polls, the temporary file's first listing, once the path
/// names the new file and the run that is not killed. After each kill: the committed seq is the one before, a
/// flush's or the compaction's, and the path names the compacted file exactly at the latter; `verify --deep`
/// passes with every reference bound; the application's read-only open shows every document with its blob
/// byte-identical and `notes` holds no WAL record; a rerun of `persia compact` completes (one commit on a compacted
/// file, after its open's flushes otherwise),
/// `persia container sweep` removes any temporary file left, `persia gc` collects exactly the three orphans and marks
/// every document's blob, and everything reads back after the application closes the database.
#[test]
fn kill_9_of_persia_compact_while_its_open_flushes_a_backlog_loses_nothing() {
    if child_env().is_some() {
        return;
    }
    let _serial = serial();
    let seed = base_seed(0x5eed_1048_c0a7);
    let mut rng = Rng(seed);
    let template = KeptOnFailure::new();
    let (source, docs) = flushing_backlog_database(template.path(), false);
    let s0 = container_seq(&source);
    let s_compact = {
        let dir = tempfile::tempdir().unwrap();
        let path = copy_database(&source, dir.path());
        let done = compact_report(&cli_compact(&path), "calibration");
        done["seq"].as_u64().unwrap()
    };
    eprintln!("seed {seed}: seq {s0}, {s_compact} after a compaction that is not killed");
    assert!(
        s_compact >= s0 + 2,
        "seed {seed}: the open flushes the backlog in at least one commit, then one compacts"
    );
    // The flush writes a segment of more than 3 MiB (the replay-time flush test measures it); the compacted file holds
    // it.
    let grew = CompactKill::Grew(rng.range(1 << 20, 3 << 20));
    let mid_copy = CompactKill::TempBytes(rng.range(64 << 10, 3 << 20));
    let points = if cfg!(feature = "slow") {
        vec![
            CompactKill::Spawned,
            CompactKill::Polls(rng.range(1, 5000)),
            grew,
            CompactKill::TempSeen,
            mid_copy,
            CompactKill::Replaced,
            CompactKill::Never,
        ]
    } else {
        vec![grew, mid_copy]
    };
    let (mut mid_flush, mut mid_rewrite) = (0, 0);
    for at in points {
        let ctx = format!("seed {seed} ({at:?})");
        let dir = KeptOnFailure::new();
        let path = copy_database(&source, dir.path());
        let inode = std::fs::metadata(&path).unwrap().ino();
        let landed = match run_compact_until(&path, at) {
            Err(out) => {
                let done = compact_report(&out, &ctx);
                assert_eq!(done["seq"], s_compact, "{ctx}: {done}");
                None
            }
            Ok(landed) => Some(landed),
        };
        let seq = container_seq(&path);
        let replaced = std::fs::metadata(&path).unwrap().ino() != inode;
        eprintln!(
            "{ctx}: killed {landed:?} (None: exited), seq {seq}, replaced {replaced}, temporary files {:?}",
            compact_temps(&path)
        );
        assert!(
            (s0..=s_compact).contains(&seq),
            "{ctx}: seq {seq} is none of the run's"
        );
        assert_eq!(
            replaced,
            seq == s_compact,
            "{ctx}: the path names the compacted file exactly at its seq"
        );
        assert!(
            landed.as_ref().is_none_or(|l| !l.replaced || replaced),
            "{ctx}: the path named the compacted file at the kill, and no longer does"
        );
        mid_flush += u64::from(landed.as_ref().is_some_and(|l| l.grown && !l.temp));
        mid_rewrite += u64::from(landed.as_ref().is_some_and(|l| l.temp) && !replaced);
        let v = verify(&path, true, &ctx);
        assert_eq!(v.referenced, docs.len() as u64, "{ctx}: {v:?}");
        let wal = check_two(&path, &docs, &ctx);
        assert_eq!(wal.doc_count, 0, "{ctx}: notes holds no WAL record");

        let again = compact_report(&cli_compact(&path), &format!("{ctx}: rerun"));
        // Once compacted, the backlog is flushed: the rerun only compacts. Before, its open may flush again.
        let rerun_seq = again["seq"].as_u64().unwrap();
        if seq == s_compact {
            assert_eq!(rerun_seq, seq + 1, "{ctx}: rerun {again}");
        } else {
            assert!(rerun_seq > seq, "{ctx}: rerun {again}");
        }
        let swept = persia(&["container", "sweep", arg(&path)]);
        assert!(
            swept.status.success(),
            "{ctx}: container sweep: {}",
            String::from_utf8_lossy(&swept.stderr)
        );
        assert!(
            compact_temps(&path).is_empty(),
            "{ctx}: a temporary file is left"
        );
        let done = gc_report(&cli_gc_2h(&path), &format!("{ctx}: gc"));
        assert_eq!(done["missing"], serde_json::json!([]), "{ctx}: {done}");
        assert_eq!(done["marked"]["blobs"], docs.len(), "{ctx}: {done}");
        assert_eq!(done["deleted"]["blobs"], 3, "{ctx}: {done}");
        let v = verify(&path, true, &format!("{ctx}: after gc"));
        assert_eq!(
            (v.referenced, v.bound, v.orphan_chunks),
            (docs.len() as u64, docs.len() as u64, 0),
            "{ctx}: {v:?}"
        );
        check_two(&path, &docs, &format!("{ctx}: after gc"));
        close_with_the_application(&path);
        check_two(&path, &docs, &format!("{ctx}: closed"));
    }
    assert!(
        mid_flush > 0,
        "seed {seed}: no kill landed inside the open's flush"
    );
    assert!(
        mid_rewrite > 0,
        "seed {seed}: no kill landed inside the compaction's rewrite"
    );
}
