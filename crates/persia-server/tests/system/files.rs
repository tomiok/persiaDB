//! Two servers and one file, and a file that goes away or is cut (SPEC §4.5.1, §8.4, §12.2 "Errors", §14).

use super::*;

/// The writer lock, between processes: the second server exits 1, not 3 (nothing is corrupt), and the first
/// goes on as if nothing happened.
#[test]
fn a_second_server_on_the_same_file_exits_with_one_and_the_first_goes_on() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");
    let server = Server::start(&path, "first");
    let runtime = support::Runtime::new();
    let mut client = runtime.client(server.addr);
    let before = runtime
        .within(LIMIT, client.create_collection(named("one")))
        .unwrap()
        .into_inner()
        .manifest_seq;

    for flags in [&[][..], &["--must-exist"], &["--log-level", "trace"]] {
        let mut second = command(&path);
        second.args(flags);
        let Err((exit, log)) = Server::launch(second) else {
            panic!("two servers serve one file ({flags:?})");
        };
        assert_eq!(exit.code(), Some(1), "{flags:?}: {log}");
        let failure = log.lines().last().unwrap();
        assert!(
            failure.starts_with(&format!("persia-server: opening {}: ", path.display())),
            "{flags:?}: {log}"
        );
        assert!(!log.contains("panicked"), "{flags:?}: {log}");
    }

    // The first server is still the writer, and what it answered is still there.
    let after = runtime
        .within(LIMIT, client.create_collection(named("two")))
        .unwrap()
        .into_inner()
        .manifest_seq;
    assert!(after > before);
    let listed = runtime
        .within(LIMIT, client.list_collections(listing(after)))
        .unwrap()
        .into_inner();
    assert_eq!(listed.names, ["one", "two"]);
    drop(client);
    drop(runtime);
    server.stop_cleanly("first");

    // The stop released the lock: the next server opens the file and serves both collections.
    let server = Server::start(&path, "next");
    {
        let runtime = support::Runtime::new();
        let mut client = runtime.client(server.addr);
        let listed = runtime
            .within(LIMIT, client.list_collections(listing(after)))
            .unwrap()
            .into_inner();
        assert_eq!(listed.names, ["one", "two"]);
    }
    server.stop_cleanly("next");
}

/// Paths that name no database (SPEC §14): bytes that are not a database, or not a whole one, exit 3 and are
/// left as they were (a create never replaces a file, §4.5.1); what is not a file at all exits 1. No case
/// depends on a permission, which a test run as root would not be refused.
#[test]
fn a_path_that_is_no_database_exits_with_three_for_its_bytes_and_one_otherwise() {
    let dir = tempfile::tempdir().unwrap();
    let at = |name: &str| dir.path().join(name);
    // A whole database, to cut.
    Db::open(at("whole.persia")).unwrap().close().unwrap();
    let whole = std::fs::read(at("whole.persia")).unwrap();
    assert!(whole.len() >= 12_288, "{} bytes", whole.len());

    std::fs::write(at("empty"), b"").unwrap();
    std::fs::write(at("zeros"), vec![0_u8; 12_288]).unwrap();
    std::fs::write(at("header"), whole.get(..4096).unwrap()).unwrap();
    std::fs::write(at("one-slot"), whole.get(..6000).unwrap()).unwrap();
    std::fs::create_dir(at("directory")).unwrap();
    let fifo = Command::new("mkfifo").arg(at("fifo")).status().unwrap();
    assert!(fifo.success());
    std::os::unix::fs::symlink(at("loop"), at("loop")).unwrap();

    for (name, status) in [
        ("empty", 3),
        ("zeros", 3),
        ("header", 3),
        ("one-slot", 3),
        ("directory", 1),
        ("fifo", 1),
        ("loop", 1),
        ("whole.persia/below", 1),
    ] {
        let path = at(name);
        // Only the files: reading the FIFO would wait for a writer.
        let before = (status == 3).then(|| std::fs::read(&path).unwrap());
        let Err((exit, log)) = Server::launch(command(&path)) else {
            panic!("{name}: served");
        };
        assert_eq!(exit.code(), Some(status), "{name}: {log}");
        assert!(log.starts_with("persia-server: "), "{name}: {log}");
        assert_eq!(log.lines().count(), 1, "{name}: one line for people: {log}");
        if let Some(before) = before {
            assert_eq!(
                std::fs::read(&path).unwrap(),
                before,
                "{name}: the file was changed"
            );
        }
    }
    // The whole one is served.
    Server::start(&at("whole.persia"), "whole").stop_cleanly("whole");
}

/// The file is removed while the server runs. The SPEC does not say what the server answers from then on
/// (today it goes on writing to the file it holds, which no path names any more, and answers as before), so
/// the calls are made and not judged. What the SPEC does say still holds: the server does not end by itself,
/// and SIGTERM stops it. The test waits for that up to its own [`LIMIT`], which is not the stop bound of SPEC
/// §14: that bound does not cover the close.
#[test]
fn a_file_removed_under_the_server_does_not_hold_the_stop() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");
    let mut server = Server::start(&path, "removed");
    {
        let runtime = support::Runtime::new();
        let mut client = runtime.client(server.addr);
        runtime
            .within(LIMIT, client.create_collection(named("a")))
            .unwrap();
        std::fs::remove_file(&path).unwrap();
        // Each call ends, whatever it answers.
        let _ = runtime.within(LIMIT, client.create_collection(named("b")));
        let document = putting("a", vec![bare("after")]);
        let _ = put(&runtime, &mut client, vec![document]);
        let _ = runtime.within(LIMIT, client.commit(proto::CommitRequest {}));
        let _ = runtime.within(LIMIT, client.list_collections(listing(0)));
        let _ = runtime.within(LIMIT, client.stats(proto::StatsRequest {}));
    }
    assert!(server.is_running());
    let (exit, log) = server.stop();
    // 0 today; 1 would be a close that reports the file gone. Never a signal's death or a panic's 101.
    assert!(matches!(exit.code(), Some(0 | 1)), "{exit}: {log}");
    assert!(!log.contains("panicked"), "{log}");
    // The client's connection ended with its runtime, before the signal: the stop did not need its bound.
    assert!(!log.contains(CUT_AT_THE_BOUND), "{log}");
}

/// A file cut under the server (ROADMAP 13.0.22's case in its local form; the in-process tests are
/// `a_read_of_missing_bytes_is_the_servers_and_its_cause_is_logged` and
/// `a_get_whose_segment_bytes_are_gone_answers_data_loss`, whose file this is). The file is built through the
/// embedded API and closed, then the server is started on it, then it is cut to its first 16384 bytes: a process
/// that wrote a file still reads what it wrote, and this server wrote none of it.
///
/// Every `Get` then returns its document, whole, or answers `DATA_LOSS` as `PERSIA_CORRUPT`: the server's
/// failure, with the fixed text, the request id, and nothing of the file. Most fail (1994 of the 2000 in a run of
/// this test); the test asks for half. The cause is in the binary's log, one `ERROR` line under the id of the call.
///
/// The server opens read-write, so it maps nothing and a cut file is an error, not a signal: it goes on, and
/// SIGTERM stops it. What the close of a cut file answers is not this test's (ROADMAP 13.0.26): the exit status
/// is 0 or 1, as for a file that was removed.
#[test]
fn a_file_cut_under_the_server_answers_data_loss_and_logs_the_cause() {
    const DOCUMENTS: u32 = 2000;
    const CUT: u64 = 16384;
    let context = "a cut file";

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");
    let db = Db::open(&path).unwrap();
    let notes = db
        .create_collection_json(
            r#"{"name": "notes", "fields": {"body": {"type": "text", "stored": true}}}"#,
        )
        .unwrap();
    let schema = notes.schema().unwrap();
    // Bodies that differ, drawn from 256 words: the file is several times the cut whatever the compression makes
    // of them, and its index stays small. The numbers are fixed, as the in-process tests have them: no seed.
    let mut drawn = 0x9e37_79b9_u32;
    let documents: Vec<Document> = (0..DOCUMENTS)
        .map(|n| {
            let body: Vec<String> = (0..12)
                .map(|_| {
                    drawn = drawn.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    format!("w{:02x}", drawn >> 24)
                })
                .collect();
            let json = format!(r#"{{"id": "n{n:04}", "body": "{}"}}"#, body.join(" "));
            Document::from_json(&json, &schema).unwrap()
        })
        .collect();
    // One batch: one sync, where a put for each document would sync 2000 times.
    notes.put_batch(&documents).unwrap();
    // The text `Get` returns for each document, read before the file is closed.
    let texts: Vec<(String, String)> = (0..DOCUMENTS)
        .map(|n| {
            let id = format!("n{n:04}");
            let text = notes.get_json(&id).unwrap().unwrap();
            (id, text)
        })
        .collect();
    db.close().unwrap();
    // Under 1 MiB, so no compaction is ever due (SPEC §4.6) and nothing replaces the file while it is cut.
    let len = std::fs::metadata(&path).unwrap().len();
    assert!((4 * CUT..1 << 20).contains(&len), "{len} bytes");

    let mut server = Server::start(&path, context);
    let cut = std::fs::OpenOptions::new().write(true).open(&path);
    cut.unwrap().set_len(CUT).unwrap();

    let directory = dir.path().display().to_string();
    let mut failed = Vec::new();
    {
        let runtime = support::Runtime::new();
        let mut client = runtime.client(server.addr);
        for (id, text) in &texts {
            match get(&runtime, &mut client, "notes", id) {
                Ok(found) => assert_eq!(
                    found.as_ref(),
                    Some(text),
                    "{context}: {id:?} is answered, and is not the document"
                ),
                Err(status) => {
                    let what = format!("{context}: {id:?}");
                    resources::assert_server_side(&status, Code::DataLoss, "PERSIA_CORRUPT", &what);
                    assert!(!status.message().contains(&directory), "{what}: {status}");
                    assert!(!status.message().contains("offset"), "{what}: {status}");
                    failed.push(request_id(status.metadata()).unwrap());
                }
            }
        }
    }
    assert!(
        failed.len() >= texts.len() / 2,
        "{context}: {} of {DOCUMENTS} reads failed",
        failed.len()
    );
    assert!(server.is_running(), "{context}: {}", server.log());

    let (exit, log) = server.stop();
    // 0 or 1: the close of a cut file. Never a signal's death or a panic's 101.
    assert!(matches!(exit.code(), Some(0 | 1)), "{context}: {exit}");
    assert!(!log.contains("panicked"), "{context}: {log}");
    // The client's connection ended with its runtime, before the signal: the stop did not need its bound.
    assert!(!log.contains(CUT_AT_THE_BOUND), "{context}: {log}");
    // The cause of each failed call is logged once, as an error, under the call's id: the first and the last.
    for id in failed.first().into_iter().chain(failed.last()) {
        let lines: Vec<&str> = log.lines().filter(|line| line.contains(id)).collect();
        assert_eq!(lines.len(), 1, "{context}: the lines of {id}: {lines:#?}");
        let logged = |line: &&str| line.contains("ERROR") && line.contains("PERSIA_CORRUPT");
        assert!(lines.iter().all(logged), "{context}: {lines:#?}");
    }
    println!(
        "files: {context}: {} of {DOCUMENTS} reads answered DATA_LOSS, the others their document; {exit}",
        failed.len()
    );
}

/// A failure whose line cannot be written keeps its exit status (SPEC §14): standard error is `/dev/full`, a log
/// redirected to a file on a full disk. The line is dropped, the status is the failure's, not a panic's.
#[test]
fn a_failure_whose_line_cannot_be_written_keeps_its_exit_status() {
    let dir = tempfile::tempdir().unwrap();
    let corrupt = dir.path().join("notes.txt");
    std::fs::write(&corrupt, b"not a database\n").unwrap();
    let missing = dir.path().join("missing.persia");
    for (path, flags, status) in [(&corrupt, &[][..], 3), (&missing, &["--must-exist"][..], 1)] {
        let full = std::fs::OpenOptions::new()
            .write(true)
            .open("/dev/full")
            .unwrap();
        let mut child = command(path)
            .args(flags)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(full)
            .spawn()
            .unwrap();
        // A server that wrongly started would serve for ever, its log lines dropped: the wait is bounded.
        let started = Instant::now();
        let exit = loop {
            if let Some(exit) = child.try_wait().unwrap() {
                break exit;
            }
            if started.elapsed() > LIMIT {
                child.kill().unwrap();
                child.wait().unwrap();
                panic!("{}: the server did not exit", path.display());
            }
            std::thread::sleep(Duration::from_millis(1));
        };
        assert_eq!(exit.code(), Some(status), "{}", path.display());
    }
}
