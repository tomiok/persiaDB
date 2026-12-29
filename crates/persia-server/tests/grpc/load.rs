//! The limits on load, over the channel (SPEC §12.2 "Load limits", §14; ROADMAP 13.0.12): a server started with a
//! lowered `--max-concurrent-requests`, `--request-timeout` or `--max-connections`, as the binary's flags set them.

use tonic::Status;

use super::errors::{ERROR_CODE, request_id, text};
use super::put::{bare, batch, put_count, seen};
use super::support::fed;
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

    let mut second = served.client();
    let refused = rt
        .within(LIMIT, second.stats(proto::StatsRequest {}))
        .unwrap_err();
    assert_refused(&refused, Code::Unavailable, "PERSIA_TRANSIENT", "Stats");
    assert!(
        refused.message().contains("(--max-connections)"),
        "{refused:?}"
    );
    // The health checks are answered at the limit, each on a connection of the reserve, and the first connection
    // is served meanwhile.
    assert_eq!(rt.within(LIMIT, probe(served.addr, "/livez")), 200);
    assert_eq!(rt.within(LIMIT, probe(served.addr, "/readyz")), 200);
    served.commit(&mut first);

    // The place comes free when the transport has dropped the first connection, and the second client connects
    // again when the server has closed its connection of the reserve: neither is an event a client sees, so the
    // call is tried until it is served. Meanwhile it is refused for the reserve, or finds the connection closing.
    drop(first);
    let began = std::time::Instant::now();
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
