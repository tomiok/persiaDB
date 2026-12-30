//! Two servers and one file, and a file that goes away or is cut, the container or the blob pack (SPEC §4.5.1,
//! §8.4, §9.3, §12.2 "Errors", §14).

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

/// How many documents the database that is cut holds, and the length it is cut to: its header, its two superblock
/// slots and the first bytes of its frames.
const DOCUMENTS: u32 = 2000;
const CUT: u64 = 16384;

/// A database to cut, built at `path` through the embedded API and left open with its collection `notes`: 2000
/// documents in one batch, each a stored `body` of 12 words drawn from 256. The bodies differ, so the file is
/// several times the cut whatever the compression makes of them, and its index stays small. The numbers are fixed,
/// as the in-process tests have them: no seed.
fn notes_to_cut(path: &Path) -> (Db, persia::Collection) {
    let db = Db::open(path).unwrap();
    let notes = db
        .create_collection_json(
            r#"{"name": "notes", "fields": {"body": {"type": "text", "stored": true}}}"#,
        )
        .unwrap();
    let schema = notes.schema().unwrap();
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
    (db, notes)
}

/// Closes the database of [`notes_to_cut`], starts a server on its file, and cuts the file under the server to
/// its first [`CUT`] bytes: a process that wrote a file still reads what it wrote, and this server wrote none of
/// it.
fn serve_and_cut(db: Db, path: &Path, context: &str) -> Server {
    db.close().unwrap();
    // Under 1 MiB, so no compaction is ever due (SPEC §4.6) and nothing replaces the file while it is cut.
    let len = std::fs::metadata(path).unwrap().len();
    assert!((4 * CUT..1 << 20).contains(&len), "{len} bytes");
    let server = Server::start(path, context);
    let cut = std::fs::OpenOptions::new().write(true).open(path);
    cut.unwrap().set_len(CUT).unwrap();
    server
}

/// The stop of a server whose file was cut under it, and its log: 0 or 1, the close of a cut file (what that close
/// answers is ROADMAP 13.0.26), never a signal's death or a panic's 101; and the cause of each failed call logged
/// once, as an error with the embedded code's name `code`, under the call's id: `failed`, of which the first and
/// the last are looked up.
fn stop_after_the_cut(server: Server, failed: &[String], code: &str, context: &str) -> ExitStatus {
    let (exit, log) = server.stop();
    assert!(matches!(exit.code(), Some(0 | 1)), "{context}: {exit}");
    assert!(!log.contains("panicked"), "{context}: {log}");
    // The client's connection ended with its runtime, before the signal: the stop did not need its bound.
    assert!(!log.contains(CUT_AT_THE_BOUND), "{context}: {log}");
    for id in failed.first().into_iter().chain(failed.last()) {
        let lines: Vec<&str> = log.lines().filter(|line| line.contains(id)).collect();
        assert_eq!(lines.len(), 1, "{context}: the lines of {id}: {lines:#?}");
        let logged = |line: &&str| line.contains("ERROR") && line.contains(code);
        assert!(lines.iter().all(logged), "{context}: {lines:#?}");
    }
    exit
}

/// A file cut under the server (ROADMAP 13.0.22's case in its local form; the in-process tests are
/// `a_read_of_missing_bytes_is_the_servers_and_its_cause_is_logged` and
/// `a_get_whose_segment_bytes_are_gone_answers_data_loss`, whose file this is). The file is built through the
/// embedded API and closed, then the server is started on it, then it is cut to its first 16384 bytes
/// ([`notes_to_cut`], [`serve_and_cut`]).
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
    let context = "a cut file";

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");
    let (db, notes) = notes_to_cut(&path);
    // The text `Get` returns for each document, read before the file is closed.
    let texts: Vec<(String, String)> = (0..DOCUMENTS)
        .map(|n| {
            let id = format!("n{n:04}");
            let text = notes.get_json(&id).unwrap().unwrap();
            (id, text)
        })
        .collect();
    let mut server = serve_and_cut(db, &path, context);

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

    let exit = stop_after_the_cut(server, &failed, "PERSIA_CORRUPT", context);
    println!(
        "files: {context}: {} of {DOCUMENTS} reads answered DATA_LOSS, the others their document; {exit}",
        failed.len()
    );
}

/// `Search` on a file cut under the server (SPEC §12.2 "Errors"; ROADMAP 13.0.6, 13.0.22): the file of the test
/// above, cut the same way. Before the file is closed the embedded API searches it, for a word of the bodies with
/// and without the documents of the hits, for every document, and by a filter; the server is then asked the same.
///
/// Every `Search` then finds what the whole file held, the same ids, or answers `DATA_LOSS` as `PERSIA_CORRUPT`:
/// the server's failure, with the fixed text, the request id, and nothing of the file. Never fewer hits, taken
/// for an answer. After each the server answers `Stats`. The cause is in the binary's log, one `ERROR` line under
/// the id of the call.
#[test]
fn a_search_of_a_file_cut_under_the_server_answers_data_loss_and_logs_the_cause() {
    let context = "a search of a cut file";
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");
    let (db, notes) = notes_to_cut(&path);

    // 64 of the 256 words, each asked for twice: with the ids alone, which a segment keeps apart from its
    // documents (SPEC §7.5.1), and with the documents.
    let mut requests: Vec<String> = Vec::new();
    for word in (0..256).step_by(4) {
        for projection in ["none", "all"] {
            requests.push(format!(
                r#"{{"q": "w{word:02x}", "relax": false, "limit": 10000, "projection": "{projection}"}}"#
            ));
        }
    }
    requests.push(EVERY_DOCUMENT.to_owned());
    requests.push(r#"{"filter": {"exists": "body"}, "relax": false, "limit": 10000}"#.to_owned());
    // What each finds in the whole file, read before the file is closed.
    let held: Vec<Vec<String>> = requests
        .iter()
        .map(|request| hit_ids(&notes.search_json_text(request).unwrap()))
        .collect();
    assert!(held.iter().all(|ids| !ids.is_empty()), "{context}");
    let mut server = serve_and_cut(db, &path, context);

    let directory = dir.path().display().to_string();
    let (mut failed, mut answered) = (Vec::new(), 0);
    {
        let runtime = support::Runtime::new();
        let mut client = runtime.client(server.addr);
        for (request, held) in requests.iter().zip(&held) {
            let what = format!("{context}: {request}");
            match search(&runtime, &mut client, "notes", request) {
                Ok(response) => {
                    assert_eq!(
                        hit_ids(&response),
                        *held,
                        "{what}: answered, and not with what the file held"
                    );
                    answered += 1;
                }
                Err(status) => {
                    resources::assert_server_side(&status, Code::DataLoss, "PERSIA_CORRUPT", &what);
                    assert!(!status.message().contains(&directory), "{what}: {status}");
                    assert!(!status.message().contains("offset"), "{what}: {status}");
                    failed.push(request_id(status.metadata()).unwrap());
                }
            }
            stats(&runtime, &mut client)
                .unwrap_or_else(|status| panic!("{what}: no Stats after it: {status:?}"));
        }
    }
    assert!(
        failed.len() >= requests.len() / 2,
        "{context}: {} of {} searches failed",
        failed.len(),
        requests.len()
    );
    assert!(server.is_running(), "{context}: {}", server.log());

    let exit = stop_after_the_cut(server, &failed, "PERSIA_CORRUPT", context);
    println!(
        "files: {context}: {} of {} searches answered DATA_LOSS, {answered} what the file held; {exit}",
        failed.len(),
        requests.len()
    );
}

/// `GetBlob` on a database whose pack, `<db>.blobs`, was cut under the server (SPEC §12.2 "Errors", §9.3; ROADMAP
/// 13.0.7). The file is built through the embedded API, with five blobs put in the order of their sizes, and
/// closed; then the server is started on it, and the pack is cut twice: to 100 000 bytes, which keeps the frames of
/// the first three blobs and cuts the fourth's, and to 12 288, the length of a pack with no frame.
///
/// A `GetBlob` of a blob whose frames lie past the cut answers `DATA_LOSS` as `PERSIA_CORRUPT`, as a read of a cut
/// container does (§9.3; ROADMAP 13.0.33): the bytes are gone, and the failure is the server's. Its message is the fixed
/// text with the request id, with no path and no offset. A blob whose frames lie before the
/// cut reads back whole. The empty blob has no chunk, so after the second cut it is not judged beyond that: its
/// bytes, or the same failure. After each call the server answers `Stats`, and the cause is in its log, one
/// `ERROR` line under the id of the call.
///
/// A `PutBlob` is answered the same after each cut, of new bytes and of bytes the pack held: the server appends nothing
/// to a pack that does not end where its frames do, so it never answers for a blob that the next start would refuse
/// with the whole pack. Nothing is poisoned: both health checks stay 200, and the container is written as before.
///
/// Then the pack is as the second cut left it, and a server started on it does not serve: the open fails on
/// corrupt bytes, exit status 3 (SPEC §14), with one line.
#[test]
fn a_blob_whose_pack_was_cut_under_the_server_answers_data_loss_and_logs_the_cause() {
    let context = "a cut pack";
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");
    let db = Db::open(&path).unwrap();
    let mut rng = Rng::new(seed(), 0x0C07_B10B);
    let blobs: Vec<(proto::BlobRef, Vec<u8>)> = [0, 100, 70_000, 200_000, 5_000_000]
        .into_iter()
        .map(|size| {
            let data = drawn_bytes(&mut rng, size);
            let stored = db.put_blob(&data[..], &persia::PutBlobOptions::new());
            (as_proto(&stored.unwrap()), data)
        })
        .collect();
    db.close().unwrap();
    let pack = pack_of(&path);
    let len = std::fs::metadata(&pack).unwrap().len();
    assert!(len > 5_270_100, "{context}: a pack of {len} bytes");

    let mut server = Server::start(&path, context);
    let directory = dir.path().display().to_string();
    let mut failed = Vec::new();
    {
        let runtime = support::Runtime::new();
        let mut client = reading_blobs(runtime.client(server.addr));
        // The control: the server reads every blob of the whole pack.
        for (reference, data) in &blobs {
            let read = get_blob(&runtime, &mut client, reference)
                .unwrap_or_else(|status| panic!("{context}: before the cut: {status:?}"));
            assert!(read == *data, "{context}: {reference:?} before the cut");
        }
        // Each cut, with how many of the first blobs have their frames before it, and from which blob on the
        // frames lie past it.
        for (cut, before, past) in [(100_000_u64, 3_usize, 3_usize), (12_288, 0, 1)] {
            let file = std::fs::OpenOptions::new().write(true).open(&pack);
            file.unwrap().set_len(cut).unwrap();
            for (n, (reference, data)) in blobs.iter().enumerate() {
                let what = format!("{context}: cut to {cut}, the blob of {} bytes", data.len());
                match get_blob(&runtime, &mut client, reference) {
                    Ok(read) => {
                        assert!(read == *data, "{what}: answered, and not with its bytes");
                        assert!(n < past, "{what}: answered, with its frames past the cut");
                    }
                    Err(status) => {
                        resources::assert_server_side(
                            &status,
                            Code::DataLoss,
                            "PERSIA_CORRUPT",
                            &what,
                        );
                        assert!(!status.message().contains(&directory), "{what}: {status}");
                        assert!(!status.message().contains("offset"), "{what}: {status}");
                        assert!(
                            n >= before,
                            "{what}: refused, with its frames before the cut"
                        );
                        failed.push(request_id(status.metadata()).unwrap());
                    }
                }
                stats(&runtime, &mut client)
                    .unwrap_or_else(|status| panic!("{what}: no Stats after it: {status:?}"));
            }
            let new = drawn_bytes(&mut rng, 1000);
            for data in [&new, &blobs[1].1] {
                let what = format!("{context}: cut to {cut}, a PutBlob of {} bytes", data.len());
                let refused = put_blob(&runtime, &mut client, blob_of(data.clone())).unwrap_err();
                resources::assert_server_side(&refused, Code::DataLoss, "PERSIA_CORRUPT", &what);
                failed.push(request_id(refused.metadata()).unwrap());
                assert_eq!(std::fs::metadata(&pack).unwrap().len(), cut, "{what}");
            }
            let name = format!("after-{cut}");
            runtime
                .within(LIMIT, client.create_collection(named(&name)))
                .unwrap_or_else(|status| panic!("{context}: {name}: {status:?}"));
            for check in ["/readyz", "/livez"] {
                assert_eq!(
                    load::health(server.addr, check, context),
                    200,
                    "{context}: {check}"
                );
            }
        }
    }
    assert!(
        failed.len() >= 10,
        "{context}: {} reads failed",
        failed.len()
    );
    assert!(server.is_running(), "{context}: {}", server.log());
    let exit = stop_after_the_cut(server, &failed, "PERSIA_CORRUPT", context);

    // The pack that the cut left: no server serves it.
    assert_eq!(std::fs::metadata(&pack).unwrap().len(), 12_288, "{context}");
    let Err((refused, log)) = Server::launch(command(&path)) else {
        panic!("{context}: a server serves a pack whose frames are gone");
    };
    assert_eq!(refused.code(), Some(3), "{context}: {log}");
    assert!(log.starts_with("persia-server: "), "{context}: {log}");
    assert_eq!(
        log.lines().count(),
        1,
        "{context}: one line for people: {log}"
    );
    println!(
        "files: {context}: {} of the 10 reads and 4 puts answered DATA_LOSS; {exit}; then the open: {refused}",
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
