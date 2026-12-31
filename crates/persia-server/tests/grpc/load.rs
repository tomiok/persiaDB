//! The limits on load, over the channel (SPEC §12.2 "Load limits", §14; ROADMAP 13.0.12): a server started with a
//! lowered `--max-concurrent-requests`, `--request-timeout` or `--max-connections`, as the binary's flags set them.

use std::time::Instant;

use tonic::Status;

use super::errors::{ERROR_CODE, request_id, text};
use super::put::{PUT_COUNT, bare, batch, put, put_count, seen};
use super::support::{fed, on_the_reserve};
use super::*;

/// A status of the service's own: its code, its name, and a request id.
#[track_caller]
fn assert_refused(refused: &Status, code: Code, name: &str, what: &str) {
    assert_eq!(refused.code(), code, "{what}: {refused}");
    assert_eq!(
        text(refused.metadata(), ERROR_CODE),
        Some(name),
        "{what}: {refused:?}"
    );
    assert!(!request_id(refused.metadata()).is_empty(), "{what}");
}

/// The status of a health check over HTTP/1.1, on a connection of its own that the server closes after it. On
/// the test's runtime, which also drives the server: a blocking read here would wait for a server that cannot run.
pub(super) async fn probe(addr: SocketAddr, path: &str) -> u16 {
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
    let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
    let request = format!("GET {path} HTTP/1.1\r\nhost: persia\r\nconnection: close\r\n\r\n");
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut answer = String::new();
    stream.read_to_string(&mut answer).await.unwrap();
    // The answer of a health check, not the gRPC service's: that one is a 200 too, with its status in a header.
    assert!(!answer.contains("grpc-status"), "{answer}");
    let status = answer.strip_prefix("HTTP/1.1 ").unwrap();
    status.split(' ').next().unwrap().parse().unwrap()
}

/// A call over `--max-concurrent-requests` is `UNAVAILABLE` with `PERSIA_TRANSIENT` and a request id, at once, and
/// it is the call that is refused, not its connection: after 1 500 refusals, more than the 1 024 streams a
/// connection may have reset for its own errors, the same connection is served as soon as a place is free. An open
/// `Put` stream holds its place for as long as it is open. The health checks are answered at the limit.
#[test]
fn a_call_over_the_limit_is_unavailable_and_its_connection_stays() {
    let served = Served::start_loaded(Load {
        max_concurrent_requests: 1,
        ..Load::DEFAULT
    });
    let rt = &served.runtime;
    // Two connections: the streams of one are bounded by the same number, by the transport.
    let mut holder = served.client();
    let mut other = served.client();

    let (sender, stream) = fed();
    let call = rt.spawn(async move { holder.put(stream).await });
    sender.send(batch("notes", &[bare("a")])).unwrap();
    seen(&served, &served.notes, "a");

    for n in 0..1_500 {
        let refused = rt
            .within(LIMIT, other.stats(proto::StatsRequest {}))
            .unwrap_err();
        assert_refused(&refused, Code::Unavailable, "PERSIA_TRANSIENT", "Stats");
        assert!(
            refused
                .message()
                .contains("concurrent calls, 1 (--max-concurrent-requests)"),
            "call {n}: {refused}"
        );
    }

    // A health check is not a call: the server at its limit answers both (SPEC §12.2 "Health").
    assert_eq!(rt.within(LIMIT, probe(served.addr, "/livez")), 200);
    assert_eq!(rt.within(LIMIT, probe(served.addr, "/readyz")), 200);

    // The stream ends: its place is free, and the connection that was refused 1 500 times is served.
    drop(sender);
    rt.within(LIMIT, call).unwrap().unwrap();
    rt.within(LIMIT, other.stats(proto::StatsRequest {}))
        .unwrap();
    drop(other);
    served.stop();
}

/// A `Put` stream whose client sent one message and then nothing is ended once it waited `--request-timeout` for
/// the next: `DEADLINE_EXCEEDED` with `PERSIA_CANCELLED`, the count of what it put, and a request id. The message
/// it put stays, and the connection serves the next call.
#[test]
fn a_put_stream_that_waits_for_its_client_past_the_timeout_is_ended_with_its_count() {
    let served = Served::start_loaded(Load {
        request_timeout: Duration::from_secs(1),
        ..Load::DEFAULT
    });
    let rt = &served.runtime;
    let mut client = served.client();
    // The connection is made and used first: the timeout below also times the read of the first message, and on a
    // slow machine the connect and the handshake must not count against it.
    served.commit(&mut client);

    let (sender, stream) = fed();
    sender
        .send(batch("notes", &[bare("a"), bare("b")]))
        .unwrap();
    // The sender is kept: the client neither sends nor ends its stream.
    let refused = rt.within(LIMIT, client.put(stream)).unwrap_err();
    assert_refused(&refused, Code::DeadlineExceeded, "PERSIA_CANCELLED", "Put");
    assert_eq!(put_count(&refused), Some("2"), "{refused:?}");
    assert_eq!(
        refused.message(),
        "waited more than 1 s for the stream's next message (--request-timeout)"
    );
    seen(&served, &served.notes, "b");

    served.commit(&mut client);
    drop((sender, client));
    served.stop();
}

/// At `--max-connections` a new connection is one of the health checks' reserve (SPEC §12.2 "Load limits"; ROADMAP
/// 13.0.44): a call on it is refused by the service, `UNAVAILABLE` with `PERSIA_TRANSIENT`, and the server closes
/// it a second later, so the client connects again. The health checks are answered meanwhile. Once the first
/// client's connection ended, that new connection takes its place and the call is served.
#[test]
fn a_connection_over_the_limit_is_refused_its_calls_until_one_ends() {
    let served = Served::start_loaded(Load {
        max_connections: 1,
        ..Load::DEFAULT
    });
    let rt = &served.runtime;
    let mut first = served.client();
    served.commit(&mut first);

    let (mut second, refused) = on_the_reserve(|| {
        let mut second = served.client();
        let refused = rt
            .within(LIMIT, second.stats(proto::StatsRequest {}))
            .unwrap_err();
        assert_refused(&refused, Code::Unavailable, "PERSIA_TRANSIENT", "Stats");
        (second, refused)
    });
    assert!(
        refused.message().contains("(--max-connections)"),
        "{refused:?}"
    );
    // The health checks are answered at the limit, each on a connection of the reserve, and the first connection
    // is served meanwhile.
    for path in ["/livez", "/readyz"] {
        on_the_reserve(|| assert_eq!(rt.within(LIMIT, probe(served.addr, path)), 200, "{path}"));
    }
    served.commit(&mut first);

    // The place comes free when the transport has dropped the first connection, and the second client connects
    // again when the server has closed its connection of the reserve: neither is an event a client sees, so the
    // call is tried until it is served. Meanwhile it is refused for the reserve, or finds the connection closing.
    drop(first);
    let began = Instant::now();
    loop {
        match rt.within(LIMIT, second.stats(proto::StatsRequest {})) {
            Ok(_) => break,
            Err(status) => assert!(
                began.elapsed() < LIMIT,
                "the second client was never served: {status:?}"
            ),
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    drop(second);
    served.stop();
}

/// The status tonic makes when a client's own deadline (`grpc-timeout`) passes (SPEC §12.2 "Errors"; ROADMAP
/// 13.0.42): `CANCELLED`, tonic's text, and none of the service's three keys. The generated client times the
/// header too and makes this status for its caller, so this is what a tonic client reads, whatever the server
/// sent: what the server's transport itself answers is read by a raw peer in the system tests (`load`,
/// `a_passed_grpc_timeout_is_answered_by_the_servers_transport_with_none_of_the_services_keys`).
#[track_caller]
fn assert_tonics_deadline(status: &Status, call: &str) {
    assert_eq!(status.code(), Code::Cancelled, "{call}: {status:?}");
    assert_eq!(status.message(), "Timeout expired", "{call}: {status:?}");
    for key in [ERROR_CODE, PUT_COUNT, "x-request-id"] {
        assert_eq!(
            text(status.metadata(), key),
            None,
            "{call}: {key}: {status:?}"
        );
    }
}

/// SPEC §12.2 "Errors" (ROADMAP 13.0.42): a client's deadline is kept by the transport and not by the service.
/// When it passes, the client reads tonic's status with no key of the service, and for the server the call ended
/// as one its client reset: a write whose job had started runs to its end and is applied.
///
/// The write is a `Commit` of 5 000 documents with 72 words each, under a deadline of 100 ms. No hook holds it: a
/// commit that is answered inside the deadline says nothing, and the next one has twice the documents, up to
/// 160 000 (an optimized build writes 5 000 in some 40 ms; ROADMAP 13.0.57). The memtable takes them all, so no
/// flush writes them before the commit does. No background commit runs (`Served::start_with`), so the seq moves
/// only by that `Commit`.
#[test]
fn a_passed_client_deadline_is_tonics_answer_and_a_write_that_started_is_applied() {
    let schema = r#"{"name": "notes", "fields": {"t": {"type": "text", "stored": true}}}"#;
    let options = OpenOptions::new().async_threads(1).memtable_bytes(1 << 30);
    let served = Served::start_schema(options, schema);
    let rt = &served.runtime;
    let mut client = served.client();
    let (mut first, mut documents) = (0, 5_000);
    let (before, status) = loop {
        let ids: Vec<usize> = (first..first + documents).collect();
        let messages = ids
            .chunks(500)
            .map(|ids| {
                let documents: Vec<String> = ids
                    .iter()
                    .map(|n| {
                        let words: Vec<String> = (0..72)
                            .map(|word| format!("w{:02}", (word + n) % 24))
                            .collect();
                        format!(r#"{{"id":"d{n}","t":"{}"}}"#, words.join(" "))
                    })
                    .collect();
                batch("notes", &documents)
            })
            .collect();
        let before = put(&served, &mut client, messages).unwrap();
        assert_eq!(served.stats(&mut client).manifest_seq, before);

        let mut request = tonic::Request::new(proto::CommitRequest {});
        request.set_timeout(Duration::from_millis(100));
        match rt.within(LIMIT, client.commit(request)) {
            Err(status) => break (before, status),
            Ok(_) => assert!(
                documents < 160_000,
                "a commit of {documents} documents ended inside a deadline of 100 ms"
            ),
        }
        first += documents;
        documents *= 2;
    };
    assert_tonics_deadline(&status, "Commit");

    // The handler was dropped, and its job runs on: the seq moves, by no other call.
    let started = Instant::now();
    let committed = loop {
        let seq = served.stats(&mut client).manifest_seq;
        if seq > before {
            break seq;
        }
        assert!(
            started.elapsed() < LIMIT,
            "the commit whose client gave up was not applied"
        );
        rt.block_on(tokio::task::yield_now());
    };
    // The server goes on: the next commit is answered.
    assert!(served.commit(&mut client) >= committed);
    drop(client);
    let (path, _collection, _dir) = served.stop();
    let found = on_disk(&path);
    let notes = found.collection("notes").unwrap();
    for id in [
        "d0".to_owned(),
        format!("d{first}"),
        format!("d{}", first + documents - 1),
    ] {
        assert!(notes.get(&id).unwrap().is_some(), "{id}");
    }
}

/// SPEC §12.2 "Errors" (ROADMAP 13.0.42), the other half: a write whose job was still queued when its client's
/// deadline passed never runs, and the call gives its place among the calls back when the deadline passes, not
/// when the database gets to it.
///
/// The order is forced: one thread runs the database's jobs and a held job holds it, so the `CreateCollection`
/// is queued behind it for as long as the test likes. One call at a time is admitted
/// (`--max-concurrent-requests 1`), so a call served while the job is still held shows the place given back.
#[test]
fn a_write_still_queued_when_its_clients_deadline_passed_never_runs() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");
    let runtime = Runtime::new();
    let options = OpenOptions::new()
        .async_threads(1)
        .idle_flush(NEVER)
        .commit_interval(NEVER);
    let db = runtime
        .block_on(AsyncDb::open_with(options, &path))
        .unwrap();
    let notes = runtime
        .block_on(db.create_collection_json(r#"{"name": "notes", "fields": {}}"#))
        .unwrap();
    let limits = (DEFAULT_MAX_REQUEST_BYTES, DEFAULT_MAX_RESPONSE_BYTES);
    let load = Load {
        max_concurrent_requests: 1,
        ..Load::DEFAULT
    };
    let served = Served::serve_loaded(runtime, db, notes, dir, path, Duration::MAX, limits, load);
    let rt = &served.runtime;
    let mut client = served.client();

    let (started, reading) = mpsc::channel();
    let (release, released) = mpsc::channel();
    let reader = Held {
        started: Some(started),
        released,
    };
    let held = served
        .notes
        .put_with_blob(Document::new("held"), reader, PutBlobOptions::new());
    reading.recv_timeout(LIMIT).unwrap();

    let mut request = tonic::Request::new(proto::CreateCollectionRequest {
        schema_json: r#"{"name": "late", "fields": {}}"#.to_owned(),
    });
    request.set_timeout(Duration::from_millis(50));
    let status = rt
        .within(LIMIT, client.create_collection(request))
        .unwrap_err();
    assert_tonics_deadline(&status, "CreateCollection");

    // The one place is free again while the job that held the create is still held: `Stats` queues no job.
    let waited = Instant::now();
    loop {
        match rt.within(LIMIT, client.stats(proto::StatsRequest {})) {
            Ok(_) => break,
            Err(refused) => {
                assert_refused(&refused, Code::Unavailable, "PERSIA_TRANSIENT", "Stats");
                assert!(
                    waited.elapsed() < LIMIT,
                    "the call whose deadline passed kept its place"
                );
                rt.block_on(tokio::task::yield_now());
            }
        }
    }

    release.send(()).unwrap();
    rt.within(LIMIT, held).unwrap();
    // A commit runs after every job queued before it: had the create's job run, the collection would be there.
    served.commit(&mut client);
    let names = rt
        .within(
            LIMIT,
            client.list_collections(proto::ListCollectionsRequest { min_seq: 0 }),
        )
        .unwrap()
        .into_inner()
        .names;
    assert_eq!(names, ["notes"]);
    drop(client);
    served.stop();
}

/// SPEC §12.2 "Load limits" (ROADMAP 13.0.47): a place comes back before its client can read the end of the response,
/// so a client that makes one call after another is never refused at a limit of one, whatever the response: small, one
/// of 1 MiB, which the flow-control windows cut in many, and a refusal, which is headers alone.
#[test]
fn calls_one_after_another_are_never_refused_at_a_limit_of_one() {
    let served = Served::start_loaded(Load {
        max_concurrent_requests: 1,
        request_timeout: Duration::from_secs(300),
        ..Load::DEFAULT
    });
    let rt = &served.runtime;
    let mut client = served.client();
    let data = vec![7_u8; 1 << 20];
    let stored = rt
        .within(
            LIMIT,
            client.put_blob(proto::PutBlobRequest {
                data: data.clone(),
                ..proto::PutBlobRequest::default()
            }),
        )
        .unwrap()
        .into_inner();
    for n in 0..300 {
        rt.within(LIMIT, client.stats(proto::StatsRequest {}))
            .unwrap_or_else(|status| panic!("Stats {n}: {status:?}"));
        let missing = proto::GetRequest {
            collection: "no-such".to_owned(),
            ..proto::GetRequest::default()
        };
        let refused = rt.within(LIMIT, client.get(missing)).unwrap_err();
        assert_ne!(
            text(refused.metadata(), ERROR_CODE),
            Some("PERSIA_TRANSIENT"),
            "Get {n}: {refused:?}"
        );
        if n % 10 == 0 {
            let request = proto::GetBlobRequest {
                blob_ref: stored.blob_ref.clone(),
                ..proto::GetBlobRequest::default()
            };
            let read = rt
                .within(LIMIT, client.get_blob(request))
                .unwrap_or_else(|status| panic!("GetBlob {n}: {status:?}"));
            assert!(read.into_inner().data == data, "GetBlob {n}");
        }
    }
    drop(client);
    served.stop();
}
