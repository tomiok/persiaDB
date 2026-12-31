//! What the operating system refuses (SPEC §4.5, §12.2 "Errors"): a write, of the container and of the blob pack,
//! and a file descriptor. And what the server takes of it: its peak memory under blob calls of the cap, and the memory
//! of one decoded message of small entries, both measured.

use super::support::{message, raw};
use super::*;

const FAULT: &str = "the server could not complete the call; its log has the details";

/// A status about the server's own state: the gRPC code, the embedded code's name, and a message that says the
/// code and the request id and nothing of the server's files.
pub(super) fn assert_server_side(status: &Status, grpc: Code, code: &str, context: &str) {
    assert_eq!(status.code(), grpc, "{context}: {status:?}");
    assert_eq!(error_code(status), Some(code), "{context}: {status:?}");
    let id = request_id(status.metadata()).unwrap();
    assert_eq!(
        status.message(),
        format!("{code}: {FAULT} (request id {id})"),
        "{context}"
    );
}

/// What a server under a file size limit answered before the limit refused a write.
struct Refused {
    /// The names whose create was answered.
    answered: Vec<String>,
    /// The seq of the last answered create.
    newest: u64,
    /// The name whose create was refused, and the request id of that call.
    failed: String,
    id: String,
}

/// Creates until the limit refuses one: that call answers `INTERNAL` as `PERSIA_IO`.
fn create_until_refused(runtime: &support::Runtime, client: &mut Client, context: &str) -> Refused {
    let mut answered = Vec::new();
    let mut newest = 0;
    for n in 0..2000 {
        let name = format!("c{n}");
        match runtime.within(LIMIT, client.create_collection(named(&name))) {
            Ok(created) => {
                newest = created.into_inner().manifest_seq;
                answered.push(name);
            }
            Err(status) => {
                assert_server_side(&status, Code::Internal, "PERSIA_IO", context);
                let id = request_id(status.metadata()).unwrap();
                return Refused {
                    answered,
                    newest,
                    failed: name,
                    id,
                };
            }
        }
    }
    panic!("{context}: the limit refused no write");
}

/// After a refused write the writer stops writing (SPEC §4.5): every write answers `UNAVAILABLE` as
/// `PERSIA_POISONED`, and reads are served from the last commit, which holds exactly what was answered.
fn assert_poisoned(
    runtime: &support::Runtime,
    client: &mut Client,
    refused: &Refused,
    context: &str,
) {
    let poisoned = |status: Status, what: &str| {
        let context = format!("{context}: {what}");
        assert_server_side(&status, Code::Unavailable, "PERSIA_POISONED", &context);
    };
    let commit = runtime.within(LIMIT, client.commit(proto::CommitRequest {}));
    poisoned(commit.unwrap_err(), "commit");
    let create = runtime.within(LIMIT, client.create_collection(named("later")));
    poisoned(create.unwrap_err(), "create");
    if let Some(name) = refused.answered.first() {
        let dropped = runtime.within(LIMIT, client.drop_collection(dropping(name)));
        poisoned(dropped.unwrap_err(), "drop");
    }
    let listed = runtime
        .within(LIMIT, client.list_collections(listing(refused.newest)))
        .unwrap_or_else(|status| panic!("{context}: {status:?}"))
        .into_inner();
    let mut expected = refused.answered.clone();
    expected.sort_unstable();
    assert_eq!(listed.names, expected, "{context}");
    assert_eq!(listed.manifest_seq, refused.newest, "{context}");
    let stats = runtime
        .within(LIMIT, client.stats(proto::StatsRequest {}))
        .unwrap_or_else(|status| panic!("{context}: {status:?}"));
    assert_eq!(stats.into_inner().manifest_seq, refused.newest, "{context}");
}

/// A server without the limit, over what the refused write left: recovery decides what survived (SPEC §4.5).
/// Every answered create did; the refused one may have (§12.2: a write that failed with `INTERNAL` may have
/// been applied); and the server is a writer again.
fn assert_recovered(path: &Path, refused: &Refused, context: &str) {
    verify(path, context);
    let server = Server::start(path, context);
    {
        let runtime = support::Runtime::new();
        let mut client = runtime.client(server.addr);
        let listed = runtime
            .within(LIMIT, client.list_collections(listing(refused.newest)))
            .unwrap_or_else(|status| panic!("{context}: {status:?}"))
            .into_inner();
        for name in &refused.answered {
            assert!(
                listed.names.contains(name),
                "{context}: lost {name:?}, whose create was answered"
            );
        }
        for name in &listed.names {
            assert!(
                refused.answered.contains(name) || *name == refused.failed,
                "{context}: nobody created {name:?}"
            );
        }
        runtime
            .within(LIMIT, client.create_collection(named("recovered")))
            .unwrap_or_else(|status| panic!("{context}: {status:?}"));
    }
    server.stop_cleanly(context);
    verify(path, context);
}

/// The stop of a server whose writer a refused write stopped. The close has nothing it may write, so 1 is as right
/// as 0; never a panic's 101. The embedded message, which names the failure, is in the log under the id of the
/// call that met it, `id`, and in no status.
fn stop_after_a_refused_write(mut server: Server, id: &str, context: &str) {
    assert!(server.is_running(), "{context}");
    let (exit, log) = server.stop();
    assert!(
        matches!(exit.code(), Some(0 | 1)),
        "{context}: {exit}: {log}"
    );
    assert!(!log.contains("panicked"), "{context}: {log}");
    // The client's connection ended with its runtime, before the signal: the stop did not need its bound.
    assert!(!log.contains(CUT_AT_THE_BOUND), "{context}: {log}");
    let logged =
        |line: &str| line.contains(id) && line.contains("PERSIA_IO") && line.contains("ERROR");
    assert!(log.lines().any(logged), "{context}: {log}");
}

/// A server whose file may not grow past `blocks` 512-byte blocks. Returns what the limit refused.
fn refused_at(blocks: u64) -> &'static str {
    let context = format!("{blocks} blocks");
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");
    let server = match Server::launch(command_with_file_limit(&path, blocks)) {
        Ok(server) => server,
        Err((exit, log)) => {
            // The limit is below a new database's size: the open fails, with nothing corrupt (never 3), and
            // what it left does not stop the next open.
            assert_eq!(exit.code(), Some(1), "{context}: {log}");
            assert!(!log.contains("panicked"), "{context}: {log}");
            Server::start(&path, &context).stop_cleanly(&context);
            return "the open was refused";
        }
    };

    let refused = {
        let runtime = support::Runtime::new();
        let mut client = runtime.client(server.addr);
        let refused = create_until_refused(&runtime, &mut client, &context);
        // Twice: the answers do not change with the calls.
        for _ in 0..2 {
            assert_poisoned(&runtime, &mut client, &refused, &context);
        }
        refused
    };
    stop_after_a_refused_write(server, &refused.id, &context);
    assert_recovered(&path, &refused, &context);
    "a create was refused"
}

/// The limits walk the refusal through the writes of a create: each limit refuses a different byte of them.
#[test]
fn a_write_the_file_system_refuses_fails_the_call_and_loses_nothing_answered() {
    // Every limit from an empty file up is `PERSIA_SYSTEM_FILE_LIMITS=<first>..<last>`.
    let limits: Vec<u64> = match std::env::var("PERSIA_SYSTEM_FILE_LIMITS") {
        Ok(range) => {
            let (first, last) = range.split_once("..").unwrap();
            (first.parse().unwrap()..=last.parse().unwrap()).collect()
        }
        Err(_) if cfg!(feature = "slow") => (0..=96).collect(),
        Err(_) => vec![8, 25, 26, 27, 33, 64],
    };
    let mut outcomes: BTreeMap<&str, usize> = BTreeMap::new();
    for blocks in limits {
        *outcomes.entry(refused_at(blocks)).or_default() += 1;
    }
    println!("file limits: {outcomes:?}");
}

/// ROADMAP 13.0.19's and 13.0.43's [T], on the binary and with a real fault (SPEC §12.2 "Health"): a server whose
/// writer a refused write poisoned is neither ready nor alive, and stays so. `/readyz` and `/livez` over HTTP/1.1
/// are 200 while the server serves; both are 503 from the write that failed on, answered `PERSIA_IO`, with no call
/// after it (ROADMAP 13.0.46), for `GET` and `HEAD`, check after check, with reads served between the checks.
#[test]
fn a_server_whose_writer_is_poisoned_is_neither_ready_nor_alive_and_stays_so() {
    let context = "the health of a poisoned server";
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");
    // 64 blocks: the open fits, and a create is refused after some were answered (the limits of the test above).
    let server = Server::launch(command_with_file_limit(&path, 64))
        .unwrap_or_else(|(exit, log)| panic!("{context}: the server ended ({exit}):\n{log}"));
    let addr = server.addr;
    assert_eq!(load::health(addr, "/readyz", context), 200, "{context}");
    assert_eq!(load::health(addr, "/livez", context), 200, "{context}");

    let refused = {
        let runtime = support::Runtime::new();
        let mut client = runtime.client(addr);
        let refused = create_until_refused(&runtime, &mut client, context);
        // No call since the write that failed: the node asks its database.
        assert_eq!(load::health(addr, "/livez", context), 503, "{context}");
        assert_eq!(load::health(addr, "/readyz", context), 503, "{context}");

        assert_poisoned(&runtime, &mut client, &refused, context);
        // The first blob would create the pack: not for a database that is poisoned (SPEC §9.3), which is not taken for
        // one that someone cut or moved.
        let mut blobs = reading_blobs(runtime.client(addr));
        let first = put_blob(&runtime, &mut blobs, blob_of(b"first".to_vec())).unwrap_err();
        assert_server_side(&first, Code::Unavailable, "PERSIA_POISONED", context);
        assert!(!dir.path().join("app.persia.blobs").exists(), "{context}");
        for round in 0..3 {
            let what = format!("{context}: round {round}");
            for method in ["GET", "HEAD"] {
                let (ready, answer) = load::probe(addr, method, "/readyz", &what);
                assert_eq!(ready, 503, "{what}: {method} /readyz: {answer:?}");
                let (alive, answer) = load::probe(addr, method, "/livez", &what);
                assert_eq!(alive, 503, "{what}: {method} /livez: {answer:?}");
            }
            // Reads are served meanwhile, and a served call does not make the server ready again.
            stats(&runtime, &mut client).unwrap_or_else(|status| panic!("{what}: {status:?}"));
        }
        // Still poisoned, and still neither ready nor alive after more poisoned answers.
        assert_poisoned(&runtime, &mut client, &refused, context);
        assert_eq!(load::health(addr, "/readyz", context), 503, "{context}");
        assert_eq!(load::health(addr, "/livez", context), 503, "{context}");
        refused
    };
    stop_after_a_refused_write(server, &refused.id, context);
}

/// A failure nobody was told of (SPEC §12.2 "Health"; ROADMAP 13.0.46), on the binary and with a real fault: under a
/// file size limit every `Put` is answered OK, and the commit the server makes by itself, once no write came for 10
/// seconds, has no room for its segment. No call reports it, and from then on both checks are 503: the node asks its
/// database. Reads are served, and a restart without the limit has every document.
///
/// Some 10 seconds of real time, by design: the idle flush is a timer of the binary, which has no flag for it.
#[test]
fn a_background_commit_that_fails_makes_the_server_neither_ready_nor_alive() {
    let context = "a background commit that fails";
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");
    // 256 KiB. The log takes 200 000 bytes of it; the segment, of the same texts compressed, takes some 100 000 more.
    let server = Server::launch(command_with_file_limit(&path, 512))
        .unwrap_or_else(|(exit, log)| panic!("{context}: the server ended ({exit}):\n{log}"));
    let addr = server.addr;
    let mut rng = Rng::new(seed(), 0x4613_0046);
    // Text that compression does not make much shorter.
    let mut text = |id: usize| {
        let words: Vec<String> = (0..25).map(|_| format!("{:016x}", rng.next())).collect();
        let noise = words.concat();
        format!(r#"{{"id":"d{id}","s":"{noise}"}}"#)
    };
    let mut put_texts = Vec::new();
    let failed_after = {
        let runtime = support::Runtime::new();
        let mut client = runtime.client(addr);
        let create = proto::CreateCollectionRequest {
            schema_json: STORED.to_owned(),
        };
        runtime
            .within(LIMIT, client.create_collection(create))
            .unwrap_or_else(|status| panic!("{context}: {status:?}"));
        while std::fs::metadata(&path).unwrap().len() < 200_000 {
            let document = text(put_texts.len());
            let message = putting("notes", vec![document.clone()]);
            put(&runtime, &mut client, vec![message])
                .unwrap_or_else(|status| panic!("{context}: {status:?}"));
            put_texts.push(document);
        }
        // Every write so far was answered OK, and the last of them is less than the idle flush ago.
        let last_put = Instant::now();
        assert_eq!(load::health(addr, "/readyz", context), 200, "{context}");
        assert_eq!(load::health(addr, "/livez", context), 200, "{context}");
        while load::health(addr, "/livez", context) == 200 {
            assert!(
                last_put.elapsed() < LIMIT,
                "{context}: still alive: {}",
                server.log()
            );
            std::thread::sleep(Duration::from_millis(50));
        }
        let failed_after = last_put.elapsed();
        assert_eq!(load::health(addr, "/readyz", context), 503, "{context}");
        // No call was made since the last put that was answered OK: these are the first.
        let found = get(&runtime, &mut client, "notes", "d0")
            .unwrap_or_else(|status| panic!("{context}: {status:?}"));
        assert_eq!(found.as_ref(), put_texts.first(), "{context}");
        let commit = client.commit(proto::CommitRequest {});
        let commit = runtime.within(LIMIT, commit).unwrap_err();
        assert_server_side(&commit, Code::Unavailable, "PERSIA_POISONED", context);
        assert_eq!(load::health(addr, "/livez", context), 503, "{context}");
        failed_after
    };
    let (exit, log) = server.stop();
    // The close reports what the background commit met (SPEC §14).
    assert_eq!(exit.code(), Some(1), "{context}: {log}");
    assert!(!log.contains("panicked"), "{context}: {log}");
    assert!(
        log.contains("a background commit or merge failed"),
        "{context}: {log}"
    );
    println!(
        "health: {context}: {} puts answered OK, both checks 503 {failed_after:?} after the last",
        put_texts.len()
    );

    verify(&path, context);
    let server = Server::start(&path, context);
    {
        let runtime = support::Runtime::new();
        let mut client = runtime.client(server.addr);
        for (n, document) in put_texts.iter().enumerate() {
            let found = get(&runtime, &mut client, "notes", &format!("d{n}"))
                .unwrap_or_else(|status| panic!("{context}: {status:?}"));
            assert_eq!(found.as_ref(), Some(document), "{context}: d{n}");
        }
    }
    server.stop_cleanly(context);
}

/// A collection `notes` whose documents hold one stored value, `s`: what fills the file under the limit.
const STORED: &str = r#"{"name": "notes", "fields": {"s": {"type": "stored"}}}"#;

/// The text of the document `id` of that collection, with 300 bytes of stored text: what a `Put` sends, and what
/// `Get` returns for it.
fn filling(id: &str) -> String {
    format!(r#"{{"id":"{id}","s":"{}"}}"#, "x".repeat(300))
}

/// What a server under a file size limit answered to `Put` streams before the limit refused a write.
struct RefusedPut {
    /// The ids of the documents of the answered streams, and of the messages that the refused stream's count covers.
    put: Vec<String>,
    /// How many messages of the refused stream its count covers: the refusal failed the next one.
    counted: usize,
    /// The request id of the stream that met the refusal.
    id: String,
}

/// Puts until the limit refuses a write, streams of three messages of two documents: the stream that meets the
/// refusal answers `INTERNAL` as `PERSIA_IO`, with the count of the messages it put before (SPEC §12.2 "The
/// count"). The message the refusal failed is undecided until a restart, and not judged.
///
/// No call commits here and no write pauses for the 10 seconds of the idle flush, so the write that the limit
/// refuses is a stream's own.
fn put_until_refused(runtime: &support::Runtime, client: &mut Client, context: &str) -> RefusedPut {
    let mut kept = Vec::new();
    for n in 0..2000 {
        let ids = |message: usize| (0..2).map(move |document| format!("s{n}m{message}d{document}"));
        let message = |message| putting("notes", ids(message).map(|id| filling(&id)).collect());
        match put(runtime, client, (0..3).map(message).collect()) {
            Ok(_) => kept.extend((0..3).flat_map(ids)),
            Err(status) => {
                assert_server_side(&status, Code::Internal, "PERSIA_IO", context);
                let count = put_count(&status)
                    .unwrap_or_else(|| panic!("{context}: no {PUT_COUNT}: {status:?}"));
                // Whole messages, and never the one that failed.
                let counted = match count {
                    "0" => 0,
                    "2" => 1,
                    "4" => 2,
                    _ => panic!("{context}: {PUT_COUNT} is {count}: {status:?}"),
                };
                kept.extend((0..counted).flat_map(ids));
                let id = request_id(status.metadata()).unwrap();
                return RefusedPut {
                    put: kept,
                    counted,
                    id,
                };
            }
        }
    }
    panic!("{context}: the limit refused no write");
}

/// After a refused write of a `Put` the writer stops writing (SPEC §4.5, §12.2): every later write answers
/// `UNAVAILABLE` as `PERSIA_POISONED`, a `Put` with a count of nothing, and a `Delete` too; the collection calls
/// and the seq are as [`assert_poisoned`] has them, at the commit of the one create.
fn assert_poisoned_for_documents(
    runtime: &support::Runtime,
    client: &mut Client,
    created: u64,
    refused: &RefusedPut,
    context: &str,
) {
    let collections = Refused {
        answered: vec!["notes".to_owned()],
        newest: created,
        failed: String::new(),
        id: refused.id.clone(),
    };
    assert_poisoned(runtime, client, &collections, context);
    let later = putting("notes", vec![filling("later")]);
    let later = put(runtime, client, vec![later]).unwrap_err();
    let what = format!("{context}: put");
    assert_server_side(&later, Code::Unavailable, "PERSIA_POISONED", &what);
    assert_eq!(put_count(&later), Some("0"), "{what}: {later:?}");
    if let Some(id) = refused.put.first() {
        let delete = client.delete(deleting("notes", id));
        let delete = runtime.within(LIMIT, delete).unwrap_err();
        let what = format!("{context}: delete");
        assert_server_side(&delete, Code::Unavailable, "PERSIA_POISONED", &what);
    }
}

/// A server without the limit, over what the refused write of a `Put` left: every document of an answered stream
/// and of a counted message is there, with its text, and the server is a writer again. The message that the
/// refusal failed is not judged (SPEC §12.2: it is undecided until the server restarts).
fn assert_documents_recovered(path: &Path, refused: &RefusedPut, context: &str) {
    verify(path, context);
    let server = Server::start(path, context);
    {
        let runtime = support::Runtime::new();
        let mut client = runtime.client(server.addr);
        for id in &refused.put {
            let found = get(&runtime, &mut client, "notes", id)
                .unwrap_or_else(|status| panic!("{context}: {status:?}"));
            assert_eq!(
                found,
                Some(filling(id)),
                "{context}: lost the document {id:?}, which a Put answered or counted"
            );
        }
        let after = putting("notes", vec![filling("recovered")]);
        put(&runtime, &mut client, vec![after])
            .unwrap_or_else(|status| panic!("{context}: {status:?}"));
    }
    server.stop_cleanly(context);
    verify(path, context);
}

/// A server whose file may not grow past `blocks` 512-byte blocks, and `Put` streams until the limit refuses a
/// write. Returns what the limit refused.
fn refused_put_at(blocks: u64) -> &'static str {
    let context = format!("{blocks} blocks, puts");
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");
    let Ok(server) = Server::launch(command_with_file_limit(&path, blocks)) else {
        // Below a new database's size: the test of the creates judges the refused open.
        return "the open was refused";
    };

    let runtime = support::Runtime::new();
    let mut client = runtime.client(server.addr);
    let create = proto::CreateCollectionRequest {
        schema_json: STORED.to_owned(),
    };
    let created = match runtime.within(LIMIT, client.create_collection(create)) {
        Ok(created) => created.into_inner().manifest_seq,
        Err(status) => {
            // The limit refuses the collection's create, before any document: the test of the creates walks those.
            assert_server_side(&status, Code::Internal, "PERSIA_IO", &context);
            let id = request_id(status.metadata()).unwrap();
            drop(client);
            drop(runtime);
            stop_after_a_refused_write(server, &id, &context);
            return "the create was refused";
        }
    };
    let refused = put_until_refused(&runtime, &mut client, &context);
    // Twice: the answers do not change with the calls.
    for _ in 0..2 {
        assert_poisoned_for_documents(&runtime, &mut client, created, &refused, &context);
    }
    drop(client);
    drop(runtime);
    stop_after_a_refused_write(server, &refused.id, &context);

    assert_documents_recovered(&path, &refused, &context);
    match refused.counted {
        0 => "a put was refused in its stream's first message",
        1 => "a put was refused in its stream's second message",
        _ => "a put was refused in its stream's third message",
    }
}

/// The twin of the test above for documents: the limits walk the refusal through the writes of a `Put` stream.
/// It is the one test of a writer that a failed write of a `Put` stopped: the server has no hook to fail a write
/// in process.
#[test]
fn a_put_the_file_system_refuses_fails_the_stream_with_its_count_and_loses_nothing_answered() {
    // Every limit of a range is `PERSIA_SYSTEM_PUT_FILE_LIMITS=<first>..<last>`.
    let limits: Vec<u64> = match std::env::var("PERSIA_SYSTEM_PUT_FILE_LIMITS") {
        Ok(range) => {
            let (first, last) = range.split_once("..").unwrap();
            (first.parse().unwrap()..=last.parse().unwrap()).collect()
        }
        Err(_) if cfg!(feature = "slow") => (24..=64).collect(),
        Err(_) => vec![25, 26, 27, 29, 33, 64],
    };
    let mut outcomes: BTreeMap<&str, usize> = BTreeMap::new();
    for blocks in limits {
        *outcomes.entry(refused_put_at(blocks)).or_default() += 1;
    }
    println!("file limits, puts: {outcomes:?}");
}

/// The most file descriptors the server of the next test may have.
const DESCRIPTORS: u64 = 40;

/// Waits until the server has used every descriptor it may have: `/proc` says how many are open.
fn wait_until_out_of_descriptors(server: &Server) {
    let open = || {
        let pid = server.process.child.id();
        std::fs::read_dir(format!("/proc/{pid}/fd"))
            .unwrap()
            .count() as u64
    };
    let started = Instant::now();
    while open() < DESCRIPTORS {
        assert!(
            started.elapsed() < LIMIT,
            "the server has {} descriptors open, of {DESCRIPTORS}",
            open()
        );
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// More connections than the server has file descriptors for. The connections it already has are served, writes
/// included (a commit opens no file, and neither does a `Put` or a `Get`), and when the others go away it accepts
/// again.
#[test]
fn a_server_out_of_file_descriptors_serves_the_connections_it_has() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");
    let mut server = Server::launch(command_with_descriptor_limit(&path, DESCRIPTORS))
        .unwrap_or_else(|(exit, log)| panic!("{exit}: {log}"));
    let runtime = support::Runtime::new();
    let mut client = runtime.client(server.addr);
    let first = runtime
        .within(LIMIT, client.create_collection(named("before")))
        .unwrap()
        .into_inner()
        .manifest_seq;

    // The kernel completes these; the server can accept fewer than `DESCRIPTORS` of them.
    let held: Vec<std::net::TcpStream> = (0..100)
        .map(|_| std::net::TcpStream::connect(server.addr).unwrap())
        .collect();
    wait_until_out_of_descriptors(&server);
    for round in 0..20 {
        let name = format!("during{round}");
        let created = runtime
            .within(LIMIT, client.create_collection(named(&name)))
            .unwrap_or_else(|status| panic!("{name}: {status:?}"));
        assert!(created.into_inner().manifest_seq > first);
        runtime
            .within(LIMIT, client.commit(proto::CommitRequest {}))
            .unwrap();
        // A document for the collection just created, with no commit after it, and its read: on the connection
        // the server already has.
        let document = putting(&name, vec![bare("during")]);
        put(&runtime, &mut client, vec![document])
            .unwrap_or_else(|status| panic!("{name}: {status:?}"));
        let found = get(&runtime, &mut client, &name, "during");
        let found = found.unwrap_or_else(|status| panic!("{name}: {status:?}"));
        assert_eq!(found, Some(bare("during")), "{name}");
    }
    assert!(server.is_running());

    drop(held);
    // The server has descriptors again: a new connection is made and served, within the bound.
    let mut second = runtime.within(LIMIT, connect(server.addr)).unwrap();
    let listed = runtime
        .within(LIMIT, second.list_collections(listing(0)))
        .unwrap()
        .into_inner();
    assert_eq!(listed.names.len(), 21, "{:?}", listed.names);
    drop((client, second));
    drop(runtime);
    server.stop_cleanly("descriptors");
    assert_eq!(on_disk(&path).collection_names().unwrap(), listed.names);
}

/// What a server under a file size limit answered to `PutBlob`s before the limit refused a write of the pack.
struct RefusedBlob {
    /// The blobs of the answered calls: each reference, with the bytes that were sent.
    kept: Vec<(proto::BlobRef, Vec<u8>)>,
    /// The request id of the call that met the refusal.
    id: String,
}

/// Puts blobs of drawn sizes below `largest` until the limit refuses a write of the pack, `<db>.blobs`: that call
/// answers `INTERNAL` as `PERSIA_IO`, the status of a failure of the server's own, whose message is the fixed text
/// with the request id and names no file ([`assert_server_side`]). The blob the refusal failed is undecided until
/// a restart (SPEC §12.2 "Errors": a write that failed with `INTERNAL` may have been applied), and not judged.
fn put_blobs_until_refused(
    runtime: &support::Runtime,
    client: &mut Client,
    rng: &mut Rng,
    largest: u64,
    context: &str,
) -> RefusedBlob {
    let mut kept = Vec::new();
    for _ in 0..2000 {
        let size = usize::try_from(rng.below(largest)).unwrap();
        let data = drawn_bytes(rng, size);
        match put_blob(runtime, client, blob_of(data.clone())) {
            Ok(answer) => kept.push((stored_reference(answer, &data, context), data)),
            Err(status) => {
                assert_server_side(&status, Code::Internal, "PERSIA_IO", context);
                let id = request_id(status.metadata()).unwrap();
                return RefusedBlob { kept, id };
            }
        }
    }
    panic!("{context}: the limit refused no write");
}

/// Every blob of `kept` reads back whole through `GetBlob`.
fn assert_blobs_read_back(
    runtime: &support::Runtime,
    client: &mut Client,
    kept: &[(proto::BlobRef, Vec<u8>)],
    context: &str,
) {
    for (reference, data) in kept {
        let read = get_blob(runtime, client, reference).unwrap_or_else(|status| {
            panic!("{context}: lost the blob {reference:?}, which a PutBlob answered: {status:?}")
        });
        // Not `assert_eq!`: a failure would print both blobs.
        assert!(
            read == *data,
            "{context}: the blob {reference:?} is not the bytes that were put"
        );
    }
}

/// A server whose files may not grow past `blocks` 512-byte blocks, and `PutBlob`s until the limit refuses a write
/// of the pack. Returns how many blobs were answered before.
///
/// What `Put` is held to above, for blobs. The call that meets the refusal answers a failure of the server's own,
/// with no path in its message, and the server neither ends nor hangs: it goes on answering `Stats` and reading
/// every blob it answered. The pack stops being written (§9.3; ROADMAP 13.0.33): every later `PutBlob` answers
/// `UNAVAILABLE` as `PERSIA_POISONED`, also of bytes the pack holds. The container is written as before, where the limit
/// leaves it room; but the node needs a restart, so both health checks are 503 from the refused write on. The cause is
/// in the log under the call's id. A server without the
/// limit then finds every answered blob, and stores blobs again.
fn refused_blob_at(blocks: u64, seed: u64) -> usize {
    let context = format!("seed {seed}, {blocks} blocks, blobs");
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");
    let server = Server::launch(command_with_file_limit(&path, blocks))
        .unwrap_or_else(|(exit, log)| panic!("{context}: the open was refused: {exit}: {log}"));
    let mut rng = Rng::new(seed, 0x0B10_B000 | blocks);
    // A new pack is 12 288 bytes (SPEC §9.3): blobs of at most a third of what the limit leaves after it, so that
    // the refusal comes after a few of them and at a byte that the seed draws.
    let largest = 1 + (blocks * 512).saturating_sub(12_288) / 3;

    let runtime = support::Runtime::new();
    let mut client = reading_blobs(runtime.client(server.addr));
    let refused = put_blobs_until_refused(&runtime, &mut client, &mut rng, largest, &context);
    for check in ["/readyz", "/livez"] {
        let answer = load::health(server.addr, check, &context);
        assert_eq!(
            answer, 503,
            "{context}: {check}, with no call after the refused write"
        );
    }
    // Twice: the answers do not change with the calls.
    for _ in 0..2 {
        let held = refused.kept.first().map(|(_, data)| data.clone());
        for data in [Some(drawn_bytes(&mut rng, 100)), held]
            .into_iter()
            .flatten()
        {
            let later = put_blob(&runtime, &mut client, blob_of(data)).unwrap_err();
            let what = format!("{context}: a later PutBlob");
            assert_server_side(&later, Code::Unavailable, "PERSIA_POISONED", &what);
        }
        assert_blobs_read_back(&runtime, &mut client, &refused.kept, &context);
        stats(&runtime, &mut client).unwrap_or_else(|status| panic!("{context}: {status:?}"));
    }
    // The container's own writes: from 64 blocks on it has room for these.
    let container_writes = blocks >= 64;
    if container_writes {
        let create = client.create_collection(named("after"));
        runtime
            .within(LIMIT, create)
            .unwrap_or_else(|status| panic!("{context}: {status:?}"));
        put(
            &runtime,
            &mut client,
            vec![putting("after", vec![bare("d")])],
        )
        .unwrap_or_else(|status| panic!("{context}: {status:?}"));
        runtime
            .within(LIMIT, client.commit(proto::CommitRequest {}))
            .unwrap_or_else(|status| panic!("{context}: {status:?}"));
        assert_eq!(
            load::health(server.addr, "/readyz", &context),
            503,
            "{context}"
        );
    }
    drop(client);
    drop(runtime);
    stop_after_a_refused_write(server, &refused.id, &context);

    verify(&path, &context);
    let server = Server::start(&path, &context);
    {
        let runtime = support::Runtime::new();
        let mut client = reading_blobs(runtime.client(server.addr));
        assert_blobs_read_back(&runtime, &mut client, &refused.kept, &context);
        if container_writes {
            let found = get(&runtime, &mut client, "after", "d")
                .unwrap_or_else(|status| panic!("{context}: {status:?}"));
            assert_eq!(found, Some(bare("d")), "{context}");
        }
        let data = drawn_bytes(&mut rng, 10_000);
        let answer = put_blob(&runtime, &mut client, blob_of(data.clone()))
            .unwrap_or_else(|status| panic!("{context}: no writer after the restart: {status:?}"));
        let after = vec![(stored_reference(answer, &data, &context), data)];
        assert_blobs_read_back(&runtime, &mut client, &after, &context);
    }
    server.stop_cleanly(&context);
    verify(&path, &context);
    refused.kept.len()
}

/// The twin of the tests above for blobs (ROADMAP 13.0.7): the limits walk the refusal through the writes of a
/// `PutBlob`, the pack's frames. The smallest limit that opens a new database is 25 blocks, and a new pack is 24.
#[test]
fn a_blob_the_file_system_refuses_fails_the_call_and_loses_no_blob_answered() {
    let seed = seed();
    let mut answered = Vec::new();
    for blocks in [25, 26, 27, 33, 64, 300] {
        answered.push((blocks, refused_blob_at(blocks, seed)));
    }
    println!(
        "file limits, blobs: seed {seed}: blobs answered before the refusal, by limit: {answered:?}"
    );
}

/// The peak resident memory of the process `pid`, in kB: `VmHWM` of `/proc/<pid>/status`.
pub(super) fn peak_resident_kb(pid: u32) -> u64 {
    let status = std::fs::read_to_string(format!("/proc/{pid}/status")).unwrap();
    let peak = status.lines().find_map(|line| line.strip_prefix("VmHWM:"));
    let peak = peak.unwrap().trim().trim_end_matches("kB").trim();
    peak.parse().unwrap()
}

/// One measurement, and a loose ceiling (SPEC §12.2 "Message sizes"; the bound itself is ROADMAP 13.0.12's, not
/// this test's): the peak resident memory of the server under blob calls of the cap. Eight clients at once, each
/// on a connection of its own, each one round or the `PERSIA_SYSTEM_BLOB_MEMORY_ROUNDS` asked for: a `PutBlob` of
/// 16 777 216 bytes of its own, then a `GetBlob` of that blob, compared with what was sent. So up to eight
/// messages of 16 MiB are in the server at a time, in either direction, and the writes among them take their turn
/// at the write gate.
///
/// Measured on 2026-12-26 (Linux x86-64, a debug build, 12 cores), each run of this test alone; the idle server
/// was at 16 544 to 16 800 kB in all of them. The peak (`VmHWM`):
///
/// - one round (128 MiB written), 12 runs: 229 012 to 256 748 kB (224 to 251 MiB), 14 to 16 times the blob;
/// - three rounds (384 MiB written), 16 runs: 305 384 to 404 056 kB (298 to 395 MiB), 19 to 25 times the blob and
///   2.3 to 3.1 times the 128 MiB of eight blobs.
///
/// The ceiling is 2 GiB, five times the highest of them: the test fails for a server that holds several times
/// what it does today, not for another interleaving.
///
/// One round is the default to write less: because of the disk, not of the server. Each `PutBlob` waits for its
/// bytes to be durable, and the disk of the measurement (a SATA SSD, 95 % full) stalled now and then while runs
/// followed each other. Of the 16 runs of three rounds, 4 took 14.7 s to 37.1 s for a load that took 4.7 s to
/// 5.5 s in the other 12; two of them had one `PutBlob` of 22 s and of 30 s, where the slowest is 2 s otherwise,
/// and `/proc/pressure/io` counted 13.7 s and 21.4 s of stall over them. The 12 runs of one round took 2.3 s to
/// 2.6 s, but beside the other tests 3 of 20 runs of one round were slow as well (a target of 13 s to 36 s, not
/// of 6 s). So a call of this test has a limit of its own, two minutes, and not the 40 seconds of [`LIMIT`] that
/// the calls of the other tests wait: a `PutBlob` of 22 s or of 30 s is a slow disk, and too near 40 s for a limit
/// that only a server that hangs should reach. The whole load has one bound of ten minutes. The blobs go to the
/// test's own directory, which is removed.
#[test]
fn the_peak_memory_of_concurrent_blob_calls_of_the_cap_is_measured() {
    const CLIENTS: u64 = 8;
    const CEILING_KB: u64 = 2 << 20;
    /// The most one `PutBlob` or `GetBlob` of this test may take: four times the slowest `PutBlob` seen on a
    /// stalled disk, 30 s, where [`LIMIT`] is 40 s. Eight synced writes of 16 MiB at a time wait for the disk.
    const CALL_LIMIT: Duration = Duration::from_secs(120);
    const BOUND: Duration = Duration::from_secs(600);
    let seed = seed();
    let rounds = count("PERSIA_SYSTEM_BLOB_MEMORY_ROUNDS", 1);
    let context = "memory";
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");
    let server = Server::start(&path, context);
    let (addr, pid) = (server.addr, server.process.child.id());
    let idle = peak_resident_kb(pid);

    let runtime = clients_runtime();
    let started = Instant::now();
    let clients: Vec<_> = (0..CLIENTS)
        .map(|me| {
            runtime.spawn(async move {
                let mut client = reading_blobs(connect(addr).await.unwrap());
                let mut rng = Rng::new(seed, 0x00B1_0B00 | me);
                // The slowest `PutBlob` and the slowest `GetBlob` of this client.
                let mut slowest = (Duration::ZERO, Duration::ZERO);
                for round in 0..rounds {
                    let data = drawn_bytes(&mut rng, 16_777_216);
                    let what = format!("client {me}, round {round}");
                    let sent = Instant::now();
                    let put = client.put_blob(blob_of(data.clone()));
                    let answer = tokio::time::timeout(CALL_LIMIT, put).await;
                    slowest.0 = slowest.0.max(sent.elapsed());
                    let answer = answer
                        .unwrap_or_else(|_| panic!("{what}: a PutBlob of over {CALL_LIMIT:?}"))
                        .unwrap_or_else(|status| panic!("{what}: PutBlob: {status:?}"));
                    let reference = stored_reference(answer.into_inner(), &data, &what);
                    let asked = Instant::now();
                    let get = client.get_blob(getting_blob(&reference));
                    let read = tokio::time::timeout(CALL_LIMIT, get).await;
                    slowest.1 = slowest.1.max(asked.elapsed());
                    let read = read
                        .unwrap_or_else(|_| panic!("{what}: a GetBlob of over {CALL_LIMIT:?}"))
                        .unwrap_or_else(|status| panic!("{what}: GetBlob: {status:?}"));
                    assert!(read.into_inner().data == data, "{what}: not the bytes");
                }
                slowest
            })
        })
        .collect();
    let deadline = tokio::time::Instant::now() + BOUND;
    let mut slowest = (Duration::ZERO, Duration::ZERO);
    for client in clients {
        let (put, get) = runtime
            .block_on(async { tokio::time::timeout_at(deadline, client).await })
            .unwrap_or_else(|_| panic!("{context}: a client did not end within {BOUND:?}"))
            .unwrap_or_else(|panic| panic!("{context}: a client failed: {panic}"));
        slowest = (slowest.0.max(put), slowest.1.max(get));
    }
    let took = started.elapsed();
    let peak = peak_resident_kb(pid);
    drop(runtime);
    println!(
        "resources: {context}: seed {seed}: {CLIENTS} clients, {rounds} rounds each of a PutBlob and a GetBlob of \
         16777216 bytes, in {took:?}: the server's peak resident memory (VmHWM) is {peak} kB, {idle} kB when idle; \
         the slowest PutBlob and GetBlob took {slowest:?}"
    );
    assert!(
        peak < CEILING_KB,
        "{context}: a peak of {peak} kB, over the ceiling of {CEILING_KB} kB"
    );
    server.stop_cleanly(context);
}

/// One shape of a message that is all small entries: what a decoded message costs depends on it.
struct Shape {
    /// The call the message is sent to.
    call: &'static str,
    /// What one entry is, for the printed line.
    entry: &'static str,
    /// One entry as it is encoded: a tag, a length, and the entry's own fields.
    encoded: &'static str,
    /// The gRPC code of the refusal, and its `persia-error-code`.
    refusal: (Code, &'static str),
}

/// What one request message of small entries takes in the server (SPEC §12.2 "Message sizes"; ROADMAP 13.0.12, 13.0.34;
/// ADR-0079 item 11): the figures of the SPEC are the ones this test prints. Such a message is over a cap (10 000 documents
/// of a `Put` message, 32 `user_meta` entries of a blob), and is refused by its count before it is decoded.
///
/// Four shapes, each a message that is entries and nothing else, filled to the request limit:
///
/// - `Put`: `documents_json` entries with no text, 2 bytes each on the wire (a tag and a length of 0);
/// - `PutBlob`: `user_meta` entries with no key and no value, 2 bytes each (a tag and a length of 0);
/// - `PutBlob`: `user_meta` entries with a key of one byte and a value of one byte, 8 bytes each (a tag, a length
///   of 6, and for each of the two a tag, a length and the byte);
/// - `GetBlob`: `blob_ref` written again and again, each with one `user_meta` entry with no key and no value, 4 bytes.
///
/// Each at the default request limit (17 825 792 bytes) and at a lowered one (`--max-request-bytes 1048576`), on a
/// server of its own: `VmHWM` is the peak of a process's whole life, so one process gives one figure. The message
/// is sent as bytes made by hand, so the test process builds no entry. The figure is the peak after the call less
/// the peak before it, of a debug build.
///
/// The test prints the figures and asserts that they are the message's own buffer, which doubles as it grows: at most
/// twice the message and 8 MiB. Decoded, the four shapes took 13 to 25 times the message.
#[test]
fn a_message_of_many_small_entries_is_refused_in_the_memory_of_its_bytes() {
    const SHAPES: [Shape; 4] = [
        Shape {
            call: "Put",
            entry: "documents_json entries with no text",
            encoded: "\x12\x00",
            refusal: (Code::ResourceExhausted, "PERSIA_LIMIT"),
        },
        Shape {
            call: "PutBlob",
            entry: "user_meta entries with no key and no value",
            encoded: "\x1a\x00",
            refusal: (Code::InvalidArgument, "PERSIA_INVALID_ARGUMENT"),
        },
        Shape {
            call: "PutBlob",
            entry: "user_meta entries with a key and a value of one byte each",
            encoded: "\x1a\x06\x0a\x01k\x12\x01v",
            refusal: (Code::InvalidArgument, "PERSIA_INVALID_ARGUMENT"),
        },
        Shape {
            call: "GetBlob",
            entry: "blob_refs, which the decoder merges, of one user_meta entry",
            encoded: "\x0a\x02\x2a\x00",
            refusal: (Code::InvalidArgument, "PERSIA_INVALID_ARGUMENT"),
        },
    ];
    /// The default of `--max-request-bytes`, written out, and the lowered setting.
    const LIMITS: [u32; 2] = [17_825_792, 1_048_576];
    const SLACK_KB: u64 = 8 << 10;

    let context = "decoded";
    for shape in &SHAPES {
        for limit in LIMITS {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("app.persia");
            let mut command = command(&path);
            command.args(["--max-request-bytes", &limit.to_string()]);
            let server = Server::launch(command).unwrap_or_else(|(exit, log)| {
                panic!("{context}: the server ended ({exit}) before it listened:\n{log}")
            });
            let pid = server.process.child.id();

            // As many whole entries as the limit holds: a message of the limit, or under it by less than an entry.
            let entries = usize::try_from(limit).unwrap() / shape.encoded.len();
            let payload = shape.encoded.repeat(entries);
            let bytes = u64::try_from(payload.len()).unwrap();
            let runtime = support::Runtime::new();
            let mut channel = runtime.channel(server.addr);
            // A call first, so that the idle figure holds a served connection and not only the start.
            let path_of = |call: &str| format!("/persia.v1.PersiaService/{call}");
            let answered = runtime.within(LIMIT, raw(&mut channel, &path_of("Stats"), message("")));
            assert_eq!(answered.code(), Code::Ok, "{context}: {answered:?}");
            let idle = peak_resident_kb(pid);

            let body = message(&payload);
            drop(payload);
            let refused = runtime.within(LIMIT, raw(&mut channel, &path_of(shape.call), body));
            let peak = peak_resident_kb(pid);
            let what = format!(
                "{} of {entries} {} ({} bytes each)",
                shape.call,
                shape.entry,
                shape.encoded.len()
            );
            assert_eq!(refused.code(), shape.refusal.0, "{what}: {refused:?}");
            assert_eq!(
                error_code(&refused),
                Some(shape.refusal.1),
                "{what}: {refused:?}"
            );
            assert!(
                refused.message().contains(&entries.to_string()),
                "{what}: the refusal counts the entries: {refused:?}"
            );

            let above = peak.saturating_sub(idle);
            // In tenths, so that the line needs no float: kB above idle over the message's kB.
            let tenths = above * 1024 * 10 / bytes;
            println!(
                "resources: {context}: {what}, a message of {bytes} bytes at --max-request-bytes {limit}: the \
                 server's peak resident memory (VmHWM) is {peak} kB, {idle} kB before the call: {above} kB \
                 above it, {}.{} times the message",
                tenths / 10,
                tenths % 10
            );
            let ceiling = 2 * bytes / 1024 + SLACK_KB;
            assert!(
                above < ceiling,
                "{what}: {above} kB above idle, over the ceiling of {ceiling} kB"
            );
            drop((channel, runtime));
            server.stop_cleanly(&what);
        }
    }
}
