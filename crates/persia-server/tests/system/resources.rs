//! What the operating system refuses (SPEC §4.5, §12.2 "Errors"): a write, and a file descriptor.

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
