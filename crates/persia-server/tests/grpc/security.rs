//! TLS and authentication, over the channel (SPEC §12.3; ROADMAP 13.0.11; ADR-0080): a server started with the
//! security the binary's flags set, here given to `serve` directly. Every certificate is a TEST one
//! (`tests/fixtures/tls`).

use persia_server::{ApiKeys, Security};
use tonic::codegen::http;
use tonic::transport::Channel;

use super::errors::{ERROR_CODE, request_id, text};
use super::load::probe;
use super::put::{bare, batch, seen};
use super::support::tls::{self, Peer};
use super::support::{
    SECOND_TEST_KEY, TEST_KEY, UNKNOWN_TEST_KEY, fed, message, raw, raw_with, with_key,
};
use super::*;

/// TLS with the TEST server's certificate, and nothing else asked of a peer.
fn tls_only() -> Security {
    Security {
        tls: Some(tls::server_tls()),
        ..Security::NONE
    }
}

/// A server that serves TLS with the TEST server's certificate, under the default limits.
fn start_tls() -> Served {
    Served::start_loaded(Load {
        security: tls_only(),
        ..Load::DEFAULT
    })
}

/// The status and the headers of a `POST` of `body` to `path` with this content type, or with none: a request no
/// gRPC client sends. Over HTTP/2, on `channel`.
async fn post(
    channel: &mut Channel,
    path: &str,
    content_type: Option<&str>,
    body: String,
) -> (http::StatusCode, http::HeaderMap) {
    use tonic::codegen::Service as _;
    std::future::poll_fn(|cx| channel.poll_ready(cx))
        .await
        .unwrap();
    let mut request = http::Request::builder().method("POST").uri(path);
    if let Some(content_type) = content_type {
        request = request.header("content-type", content_type);
    }
    let request = request.body(tonic::body::Body::new(body)).unwrap();
    let head = channel.call(request).await.unwrap().into_parts().0;
    (head.status, head.headers)
}

/// One message of a `CreateCollectionRequest` for a collection of this name: field 1, `schema_json`.
fn create_message(name: &str) -> String {
    let schema = format!(r#"{{"name": "{name}", "fields": {{}}}}"#);
    let len = char::from(u8::try_from(schema.len()).unwrap());
    assert!(len.is_ascii(), "a length of one byte");
    message(&format!("\u{a}{len}{schema}"))
}

/// The names `ListCollections` answers.
fn collections(served: &Served, client: &mut Client) -> Vec<String> {
    served
        .runtime
        .block_on(client.list_collections(proto::ListCollectionsRequest { min_seq: 0 }))
        .unwrap()
        .into_inner()
        .names
}

/// SPEC §12.3: with a certificate and its key the port serves TLS, 1.2 and 1.3. A client that trusts the
/// certificate's CA calls as over cleartext, and the health checks are answered on the same port over HTTP/1.1 and
/// over HTTP/2. The server offers `h2` and `http/1.1`: a peer that offers both gets `h2`, one that offers only
/// `http/1.1` gets that, one that offers none is served by its first bytes, and one that offers neither fails its
/// handshake. Over HTTP/1.1 nothing but the health checks is served, as over cleartext (505).
#[test]
fn calls_and_health_checks_are_served_over_tls() {
    let served = start_tls();
    let rt = &served.runtime;
    let addr = served.addr;
    let mut client = tls::client(rt, addr);
    let seq = served.commit(&mut client);
    assert_eq!(served.stats(&mut client).manifest_seq, seq);

    rt.block_on(async {
        let offers = |alpn: &[&'static str]| Peer {
            alpn: alpn.to_vec(),
            ..Peer::default()
        };
        let both = offers(&["h2", "http/1.1"]).connect(addr).await.unwrap();
        assert_eq!(both.get_ref().1.alpn_protocol(), Some(&b"h2"[..]));
        let reversed = offers(&["http/1.1", "h2"]).connect(addr).await.unwrap();
        assert_eq!(
            reversed.get_ref().1.alpn_protocol(),
            Some(&b"h2"[..]),
            "the server's order decides"
        );

        let mut http1 = offers(&["http/1.1"]).connect(addr).await.unwrap();
        assert_eq!(http1.get_ref().1.alpn_protocol(), Some(&b"http/1.1"[..]));
        assert_eq!(tls::get(&mut http1, "/livez").await, 200);
        assert_eq!(tls::get(&mut http1, "/readyz").await, 200);
        // Anything else over HTTP/1.1 is refused, over TLS as over cleartext.
        assert_eq!(
            tls::get(&mut http1, "/persia.v1.PersiaService/Stats").await,
            505
        );

        let mut none = Peer::default().connect(addr).await.unwrap();
        assert_eq!(none.get_ref().1.alpn_protocol(), None);
        assert_eq!(tls::get(&mut none, "/livez").await, 200);

        let neither = offers(&["spdy/3.1"]).connect(addr).await;
        assert!(neither.is_err(), "a protocol the server does not offer");

        for version in [&rustls::version::TLS12, &rustls::version::TLS13] {
            let peer = Peer {
                only: Some(version),
                ..Peer::default()
            };
            let mut stream = peer.connect(addr).await.unwrap();
            assert_eq!(stream.get_ref().1.protocol_version(), Some(version.version));
            assert_eq!(tls::get(&mut stream, "/readyz").await, 200);
        }
    });
    // The failed handshake left the server serving.
    served.commit(&mut client);
    drop(client);
    served.stop();
}

/// SPEC §12.3: with TLS the port serves TLS only. A peer that speaks cleartext to it is served nothing: no call,
/// and no health check either.
#[test]
fn a_cleartext_peer_of_a_tls_port_is_served_nothing() {
    use tokio::io::AsyncWriteExt as _;
    let served = start_tls();
    let rt = &served.runtime;
    // The generated client over cleartext: its connection fails, or its first call does.
    if let Ok(mut cleartext) = rt.connect(served.addr) {
        let refused = rt.block_on(cleartext.stats(proto::StatsRequest {}));
        assert!(refused.is_err(), "a cleartext call was served: {refused:?}");
    }
    let answer = rt.block_on(async {
        let mut stream = tokio::net::TcpStream::connect(served.addr).await.unwrap();
        stream
            .write_all(b"GET /livez HTTP/1.1\r\nhost: persia\r\n\r\n")
            .await
            .unwrap();
        tls::until_closed(&mut stream).await
    });
    assert!(
        !answer.starts_with(b"HTTP/"),
        "a cleartext health check was answered: {:?}",
        String::from_utf8_lossy(&answer)
    );
    // A TLS client is served beside them.
    let mut client = tls::client(rt, served.addr);
    served.commit(&mut client);
    drop(client);
    served.stop();
}

/// SPEC §12.2 "Health" (ADR-0080 item 8): over HTTP/2 a request that is no health check needs gRPC's content type.
/// A well-formed `CreateCollection` posted with a content type a web page may send, or with none, is refused 415
/// with no status of the service and no request id, and creates nothing: the transport's library would run it,
/// and under TLS a browser speaks HTTP/2. The same message with gRPC's content type is a call. Over TLS and over
/// cleartext alike.
#[test]
fn a_call_without_grpcs_content_type_is_refused_415_and_writes_nothing() {
    for over_tls in [true, false] {
        let served = if over_tls {
            start_tls()
        } else {
            Served::start_loaded(Load::DEFAULT)
        };
        let rt = &served.runtime;
        let mut channel = if over_tls {
            tls::channel(rt, served.addr, None).unwrap()
        } else {
            rt.channel(served.addr)
        };
        let path = "/persia.v1.PersiaService/CreateCollection";
        for content_type in [
            Some("text/plain"),
            Some("application/x-www-form-urlencoded"),
            Some("multipart/form-data"),
            Some("application/grpc-web"),
            None,
        ] {
            let (status, headers) = rt.block_on(post(
                &mut channel,
                path,
                content_type,
                create_message("posted"),
            ));
            assert_eq!(
                status,
                http::StatusCode::UNSUPPORTED_MEDIA_TYPE,
                "TLS {over_tls}, {content_type:?}"
            );
            assert!(
                !headers.contains_key("grpc-status") && !headers.contains_key("x-request-id"),
                "TLS {over_tls}, {content_type:?}: {headers:?}"
            );
        }
        let mut client = Client::new(channel.clone());
        assert_eq!(
            collections(&served, &mut client),
            ["notes"],
            "TLS {over_tls}"
        );

        // gRPC's content type, as a client's library may write it: the call runs.
        let (status, headers) = rt.block_on(post(
            &mut channel,
            path,
            Some("application/grpc+proto"),
            create_message("posted"),
        ));
        assert_eq!(status, http::StatusCode::OK, "TLS {over_tls}");
        assert!(headers.contains_key("x-request-id"), "{headers:?}");
        assert_eq!(
            collections(&served, &mut client),
            ["notes", "posted"],
            "TLS {over_tls}"
        );
        // And the plain one, which every test's calls have.
        let created = rt.block_on(raw(&mut channel, path, create_message("posted")));
        assert_eq!(created.code(), Code::AlreadyExists, "{created:?}");
        drop((client, channel));
        served.stop();
    }
}

/// How long a silent peer has in the tests of that bound: long enough that a handshake on a busy machine ends
/// inside it, short enough to wait for.
const SILENT: Duration = Duration::from_millis(1500);

/// SPEC §12.3 and §12.2 "Load limits": the 10 seconds of the peer that never speaks cover the TLS handshake and
/// the first byte of a request, counted from the accept. A peer that sends nothing, one that sends half a
/// `ClientHello`, and one that finishes its handshake and then sends no request, are each closed at the bound and
/// not before; a peer that sent a request in time stays past it. Each handshake is a task of its own, so a call
/// is served while the others stall.
#[test]
fn a_peer_that_stalls_in_or_after_its_handshake_is_closed_at_the_silent_bound() {
    use tokio::io::AsyncWriteExt as _;
    let served = Served::start_loaded(Load {
        silent_peer_bound: SILENT,
        security: tls_only(),
        ..Load::DEFAULT
    });
    let rt = &served.runtime;
    let addr = served.addr;
    let began = std::time::Instant::now();
    let (mut silent, mut half, mut idle, mut spoke) = rt.block_on(async {
        let silent = tokio::net::TcpStream::connect(addr).await.unwrap();
        let mut half = tokio::net::TcpStream::connect(addr).await.unwrap();
        let hello = Peer::default().hello();
        half.write_all(hello.split_at(hello.len() / 2).0)
            .await
            .unwrap();
        let idle = Peer::default().connect(addr).await.unwrap();
        let mut spoke = Peer::default().connect(addr).await.unwrap();
        assert_eq!(tls::get(&mut spoke, "/livez").await, 200);
        (silent, half, idle, spoke)
    });
    // Every peer was accepted before this moment, so the bound of each has passed `SILENT` after it.
    let all_accepted = std::time::Instant::now();
    // A call beside the stalled handshakes: none of them delays it.
    let mut client = tls::client(rt, addr);
    served.commit(&mut client);
    assert!(
        began.elapsed() < SILENT,
        "the test's own steps took the whole bound: {:?}",
        began.elapsed()
    );

    rt.block_on(async {
        tls::until_closed(&mut silent).await;
        tls::until_closed(&mut half).await;
        tls::until_closed(&mut idle).await;
    });
    let closed = began.elapsed();
    assert!(
        closed >= SILENT,
        "a stalled peer was closed before the bound: {closed:?}"
    );
    // At the bound, not at a later one of the transport's library, which closes a connection that sent no request
    // after 30 seconds.
    assert!(
        closed < SILENT + Duration::from_secs(10),
        "a stalled peer was closed long after the bound: {closed:?}"
    );
    // The peer that sent a request in time is served after the bound, on the same connection: after its own
    // bound, which passed a little later than the others', with a margin for the server to act on it.
    rt.block_on(async {
        let past = all_accepted + SILENT + Duration::from_millis(500);
        tokio::time::sleep_until(past.into()).await;
        assert_eq!(tls::get(&mut spoke, "/readyz").await, 200);
    });
    served.commit(&mut client);
    drop((client, spoke));
    served.stop();
}

/// SPEC §12.3 and §14: a connection counts against `--max-connections` from its accept, its handshake included,
/// and a handshake in progress when the stop begins is dropped with its connection, so it does not hold the stop.
#[test]
fn a_handshake_in_progress_holds_a_place_and_is_dropped_at_the_stop() {
    use tokio::io::AsyncWriteExt as _;
    let served = Served::start_loaded(Load {
        max_connections: 1,
        security: tls_only(),
        ..Load::DEFAULT
    });
    let rt = &served.runtime;
    let addr = served.addr;
    // A peer in the middle of its handshake holds the one place: no bound ends it here.
    let mut stalled = rt.block_on(async {
        let mut stalled = tokio::net::TcpStream::connect(addr).await.unwrap();
        let hello = Peer::default().hello();
        stalled
            .write_all(hello.split_at(hello.len() / 2).0)
            .await
            .unwrap();
        stalled
    });
    // So the next connection is one of the health checks' reserve: its call is refused, and a check is answered.
    // The server may take the two in either order of arrival; the stalled peer connected first and is accepted
    // first.
    let mut client = tls::client(rt, addr);
    let refused = rt
        .block_on(client.stats(proto::StatsRequest {}))
        .unwrap_err();
    assert_eq!(refused.code(), Code::Unavailable, "{refused:?}");
    assert!(
        refused.message().contains("(--max-connections)"),
        "{refused:?}"
    );
    rt.block_on(async {
        let mut probe = Peer::default().connect(addr).await.unwrap();
        assert_eq!(tls::get(&mut probe, "/livez").await, 200);
    });
    drop(client);
    // The stop has no bound here: it ends although the handshake never does, and the peer is closed. On the
    // server's runtime, which the peer's socket belongs to.
    let (stop, serving) = (served.stop, served.serving);
    stop.send(()).unwrap();
    rt.within(LIMIT, serving).unwrap().unwrap();
    rt.block_on(tls::until_closed(&mut stalled));
}

/// How long the stop of the test below waits for its connections: a client that keeps calling holds it for all
/// of it.
const HELD_STOP: Duration = Duration::from_secs(4);

/// SPEC §14 and §12.3: a handshake in progress when the stop begins is dropped then, with the listener, and not
/// when the transport is told of the stop, which is when the transport drops the listener's stream. A client that
/// keeps reading holds this stop to its bound, and the transport is told only then (SPEC §14); the peer in the
/// middle of its handshake is closed long before.
#[test]
fn a_handshake_in_progress_is_dropped_when_the_stop_begins() {
    use tokio::io::AsyncWriteExt as _;
    let served = Served::start_loaded_bounded(
        Load {
            security: tls_only(),
            ..Load::DEFAULT
        },
        HELD_STOP,
    );
    let rt = &served.runtime;
    let addr = served.addr;
    let mut stalled = rt.block_on(async {
        let mut stalled = tokio::net::TcpStream::connect(addr).await.unwrap();
        let hello = Peer::default().hello();
        stalled
            .write_all(hello.split_at(hello.len() / 2).0)
            .await
            .unwrap();
        stalled
    });
    // Reads are served during a stop, until its bound: a client that calls one after the other leaves no 50 ms
    // without a call in flight, so the transport is not told before the bound.
    let mut client = tls::client(rt, addr);
    served.commit(&mut client);
    let reading = rt.spawn(async move {
        let mut served = 0_u64;
        while client.stats(proto::StatsRequest {}).await.is_ok() {
            served += 1;
        }
        served
    });

    let began = std::time::Instant::now();
    served.stop.send(()).unwrap();
    rt.block_on(tls::until_closed(&mut stalled));
    let dropped = began.elapsed();
    rt.within(LIMIT, served.serving).unwrap().unwrap();
    let stopped = began.elapsed();
    let reads = rt.block_on(reading).unwrap();
    assert!(
        stopped >= HELD_STOP,
        "the stop was not held to its bound: {stopped:?}, after {reads} reads"
    );
    assert!(
        dropped < HELD_STOP / 2,
        "the handshake was dropped {dropped:?} after the stop began, which lasted {stopped:?}"
    );
}

/// The two TEST keys asked of every call, and nothing else asked of a peer: cleartext.
fn keys_only() -> Security {
    Security {
        api_keys: Some(ApiKeys::of_keys(&[TEST_KEY, SECOND_TEST_KEY])),
        ..Security::NONE
    }
}

/// A status of a call that was refused for its credentials (SPEC §12.3): `UNAUTHENTICATED` as
/// `PERSIA_UNAUTHENTICATED`, a request id, and the one text every cause has, which holds nothing of a key.
#[track_caller]
fn assert_unauthenticated(refused: &tonic::Status, what: &str) {
    assert_eq!(refused.code(), Code::Unauthenticated, "{what}: {refused}");
    assert_eq!(
        text(refused.metadata(), ERROR_CODE),
        Some("PERSIA_UNAUTHENTICATED"),
        "{what}: {refused:?}"
    );
    let id = request_id(refused.metadata());
    assert_eq!(
        refused.message(),
        format!(
            "PERSIA_UNAUTHENTICATED: the call does not carry the credentials this server asks for (request id {id})"
        ),
        "{what}"
    );
    assert!(
        !format!("{refused:?}").contains("TEST-KEY"),
        "{what}: {refused:?}"
    );
}

/// SPEC §12.3 (ROADMAP 13.0.11): with API keys a call carries one of them as `authorization: Bearer <key>`, the
/// scheme in any case. Every call of the service needs one, `Stats` included, and so does a method the service
/// does not have: a peer with no key learns nothing of what the server serves. Nothing a refused call asked for is
/// done. The health checks need no key.
#[test]
fn with_api_keys_every_call_needs_one_and_a_health_check_none() {
    let served = Served::start_loaded(Load {
        security: keys_only(),
        ..Load::DEFAULT
    });
    let rt = &served.runtime;
    let mut client = served.client();
    let mut channel = rt.channel(served.addr);

    // Either key is served, and the scheme's case does not matter.
    for authorization in [
        format!("Bearer {TEST_KEY}"),
        format!("Bearer {SECOND_TEST_KEY}"),
        format!("bearer {TEST_KEY}"),
        format!("BEARER {SECOND_TEST_KEY}"),
    ] {
        let mut request = tonic::Request::new(proto::StatsRequest {});
        request
            .metadata_mut()
            .insert("authorization", authorization.parse().unwrap());
        rt.within(LIMIT, client.stats(request))
            .unwrap_or_else(|refused| panic!("{authorization}: {refused}"));
    }
    let stats = |client: &mut Client| {
        rt.within(
            LIMIT,
            client.stats(with_key(proto::StatsRequest {}, TEST_KEY)),
        )
        .unwrap()
        .into_inner()
    };
    let list = |client: &mut Client| {
        let request = proto::ListCollectionsRequest { min_seq: 0 };
        rt.within(LIMIT, client.list_collections(with_key(request, TEST_KEY)))
            .unwrap()
            .into_inner()
            .names
    };
    let before = (stats(&mut client).manifest_seq, list(&mut client));

    // Every call of the protocol with no key, each with a message it would be served for or refused for by its
    // own rule; and a method that does not exist, which a server without keys answers `UNIMPLEMENTED`.
    let create = create_message("made-without-a-key");
    for (call, body) in [
        ("CreateCollection", create.as_str()),
        ("ListCollections", ""),
        ("DropCollection", ""),
        ("Put", ""),
        ("Delete", ""),
        ("Get", ""),
        ("Search", ""),
        ("PutBlob", ""),
        ("GetBlob", ""),
        ("Commit", ""),
        ("Stats", ""),
        ("NoSuchCall", ""),
    ] {
        let path = format!("/persia.v1.PersiaService/{call}");
        let body = if body.is_empty() {
            message("")
        } else {
            body.to_owned()
        };
        let refused = rt.within(LIMIT, raw(&mut channel, &path, body));
        assert_unauthenticated(&refused, call);
    }
    // The generated client's calls too, on its own connection.
    let refused = rt
        .within(LIMIT, client.stats(proto::StatsRequest {}))
        .unwrap_err();
    assert_unauthenticated(&refused, "Stats");
    let refused = rt
        .within(LIMIT, client.commit(proto::CommitRequest {}))
        .unwrap_err();
    assert_unauthenticated(&refused, "Commit");

    // Nothing a refused call asked for was done: no collection, no commit.
    assert_eq!((stats(&mut client).manifest_seq, list(&mut client)), before);

    // A health check is not a call, and carries no key (SPEC §12.2 "Health").
    assert_eq!(rt.within(LIMIT, probe(served.addr, "/livez")), 200);
    assert_eq!(rt.within(LIMIT, probe(served.addr, "/readyz")), 200);
    drop((client, channel));
    served.stop();
}

/// SPEC §12.3: the header is `authorization: Bearer <key>` and nothing else. Any other form of it, a key outside
/// the rule of a key, a key the server does not hold, and two headers are each refused as a call with no header
/// is, with the call's request id; the same request with the key alone is then served on the same connection.
#[test]
fn a_header_of_another_form_or_with_an_unknown_key_is_refused() {
    let served = Served::start_loaded(Load {
        security: keys_only(),
        ..Load::DEFAULT
    });
    let rt = &served.runtime;
    let mut channel = rt.channel(served.addr);
    let bearer = format!("Bearer {TEST_KEY}");
    let unknown = format!("Bearer {UNKNOWN_TEST_KEY}");
    let basic = format!("Basic {TEST_KEY}");
    let two_spaces = format!("Bearer  {TEST_KEY}");
    let no_space = format!("Bearer{TEST_KEY}");
    let more = format!("Bearer {TEST_KEY} more");
    let short = format!("Bearer {}", TEST_KEY.get(..31).unwrap());
    let long = format!("Bearer {}", "k".repeat(513));
    // Its digest is the one of a key the server holds only if the server compares less than the whole key.
    let longer = format!("Bearer {TEST_KEY}{TEST_KEY}");
    // A scheme as long as `Bearer`, with a key the server holds.
    let digest = format!("Digest {TEST_KEY}");
    let forms: [(&str, Vec<&str>); 12] = [
        ("an-unknown-key", vec![&unknown]),
        ("another-scheme", vec![&basic]),
        ("another-scheme-of-six-letters", vec![&digest]),
        ("no-scheme", vec![TEST_KEY]),
        ("two-spaces", vec![&two_spaces]),
        ("no-space", vec![&no_space]),
        ("text-after-the-key", vec![&more]),
        ("a-short-key", vec![&short]),
        ("a-long-key", vec![&long]),
        ("a-key-twice-as-long", vec![&longer]),
        ("the-key-twice", vec![&bearer, &bearer]),
        ("a-key-and-another", vec![&unknown, &bearer]),
    ];
    for (id, values) in &forms {
        let mut headers = vec![("x-request-id", *id)];
        headers.extend(values.iter().map(|value| ("authorization", *value)));
        let path = "/persia.v1.PersiaService/Stats";
        let refused = rt.within(LIMIT, raw_with(&mut channel, path, &headers, message("")));
        assert_unauthenticated(&refused, id);
        assert_eq!(request_id(refused.metadata()), *id);
    }
    // And the same request with the key alone is served, on the connection that was refused all of those.
    let headers = [("x-request-id", "the-key"), ("authorization", &bearer)];
    let path = "/persia.v1.PersiaService/Stats";
    let answer = rt.within(LIMIT, raw_with(&mut channel, path, &headers, message("")));
    assert_eq!(answer.code(), Code::Ok, "{answer}");
    drop(channel);
    served.stop();
}

/// SPEC §12.3 (ADR-0080 item 4): a call with no key is refused at its headers. Before any message of it is read: a
/// `Put` whose client sends nothing and never ends its stream is answered. Without a place among
/// `--max-concurrent-requests`: at the limit it is still refused for its key, where a call with a key is refused
/// for the load. And it is the call that is refused, not its connection: after 1 500 refusals, more than the 1 024
/// streams a connection may have reset for its own errors, the same connection serves a call with a key.
#[test]
fn a_call_without_a_key_is_refused_at_its_headers_and_takes_no_place() {
    let served = Served::start_loaded(Load {
        max_concurrent_requests: 1,
        security: keys_only(),
        ..Load::DEFAULT
    });
    let rt = &served.runtime;
    let mut holder = served.client();
    let mut other = served.client();

    // A `Put` with a key holds the one place for as long as its stream is open.
    let (sender, stream) = fed();
    let held = rt.spawn(async move { holder.put(with_key(stream, TEST_KEY)).await });
    sender.send(batch("notes", &[bare("a")])).unwrap();
    seen(&served, &served.notes, "a");

    // A `Put` with no key, which sends no message and keeps its stream open: answered all the same.
    let (silent, stream) = fed::<proto::PutRequest>();
    let refused = rt.within(LIMIT, other.put(stream)).unwrap_err();
    assert_unauthenticated(&refused, "Put");
    drop(silent);

    for n in 0..1_500 {
        // With a key the call is refused for the load: the place is held. It authenticated all the same, so the
        // connection is not slowed, as one is after sixteen refusals for credentials in a row (SPEC §12.3).
        if n % 16 == 0 {
            let refused = rt
                .within(
                    LIMIT,
                    other.stats(with_key(proto::StatsRequest {}, TEST_KEY)),
                )
                .unwrap_err();
            assert_eq!(refused.code(), Code::Unavailable, "{refused}");
            assert_eq!(
                text(refused.metadata(), ERROR_CODE),
                Some("PERSIA_TRANSIENT")
            );
        }
        let refused = rt
            .within(LIMIT, other.stats(proto::StatsRequest {}))
            .unwrap_err();
        assert_unauthenticated(&refused, &format!("call {n}"));
    }

    // The stream ends: the place is free, and the connection that was refused 1 501 times for its key is served.
    drop(sender);
    rt.within(LIMIT, held).unwrap().unwrap();
    rt.within(
        LIMIT,
        other.stats(with_key(proto::StatsRequest {}, TEST_KEY)),
    )
    .unwrap();
    drop(other);
    served.stop();
}

/// SPEC §12.3: keys and TLS together, which is how a key crosses a network. Over TLS a call with a key is served
/// and one without is refused, and the health checks need none.
#[test]
fn a_key_is_asked_for_over_tls_as_over_cleartext() {
    let served = Served::start_loaded(Load {
        security: Security {
            tls: Some(tls::server_tls()),
            ..keys_only()
        },
        ..Load::DEFAULT
    });
    let rt = &served.runtime;
    let addr = served.addr;
    let mut client = tls::client(rt, addr);
    rt.within(
        LIMIT,
        client.stats(with_key(proto::StatsRequest {}, TEST_KEY)),
    )
    .unwrap();
    let refused = rt
        .within(LIMIT, client.stats(proto::StatsRequest {}))
        .unwrap_err();
    assert_unauthenticated(&refused, "Stats");
    let refused = rt
        .within(
            LIMIT,
            client.stats(with_key(proto::StatsRequest {}, UNKNOWN_TEST_KEY)),
        )
        .unwrap_err();
    assert_unauthenticated(&refused, "Stats with an unknown key");
    rt.block_on(async {
        let mut http1 = Peer {
            alpn: vec!["http/1.1"],
            ..Peer::default()
        }
        .connect(addr)
        .await
        .unwrap();
        assert_eq!(tls::get(&mut http1, "/livez").await, 200);
        assert_eq!(tls::get(&mut http1, "/readyz").await, 200);
    });
    drop(client);
    served.stop();
}

/// TLS with the TEST server's certificate that asks for client certificates of the TEST CA; and the two TEST keys,
/// when `keys`.
fn mtls(keys: bool) -> Security {
    Security {
        tls: Some(tls::server_mtls()),
        api_keys: keys.then(|| ApiKeys::of_keys(&[TEST_KEY, SECOND_TEST_KEY])),
    }
}

/// TEST certificates the server's handshake refuses under the TEST CA (SPEC §12.3): one of another CA, one that
/// expired, one that is not valid yet, and the TEST server's own, which the TEST CA signed for servers and not for
/// clients (its extended key usage is `serverAuth`).
const REFUSED_CLIENTS: [(&str, &str); 4] = [
    tls::OTHER_CLIENT,
    tls::EXPIRED_CLIENT,
    tls::FUTURE_CLIENT,
    tls::SERVER,
];

/// Whether a peer that presents `identity` is served nothing by the server at `addr`: its handshake fails, or,
/// where the client's side of the handshake ends before the server has read the certificate (TLS 1.3), the
/// connection is closed with no answer to the health check the peer asked.
async fn is_served_nothing(addr: SocketAddr, peer: &Peer) -> bool {
    use tokio::io::AsyncWriteExt as _;
    let Ok(mut stream) = peer.connect(addr).await else {
        return true;
    };
    // The write itself may fail: the server has closed by then, or closes meanwhile.
    let _ = stream
        .write_all(b"GET /livez HTTP/1.1\r\nhost: persia\r\n\r\n")
        .await;
    let closed = tokio::time::timeout(LIMIT, tls::until_closed(&mut stream)).await;
    let Ok(answer) = closed else {
        panic!("the server did not close the connection");
    };
    answer.is_empty()
}

/// SPEC §12.3 "Client certificates" (ROADMAP 13.0.11): with the clients' CAs, a client that presents a certificate
/// of one of them is served. A peer that presents none finishes its handshake and reads the health checks; each of
/// its calls is refused `UNAUTHENTICATED` with `PERSIA_UNAUTHENTICATED`, at its headers, and nothing it asked for
/// is done. A peer that presents a certificate of another CA, or one that is not valid any more, fails its
/// handshake and is served nothing, not a health check either. Under TLS 1.2 and under TLS 1.3.
#[test]
fn with_a_client_ca_a_call_needs_a_client_certificate_and_a_health_check_none() {
    let served = Served::start_loaded(Load {
        security: mtls(false),
        ..Load::DEFAULT
    });
    let rt = &served.runtime;
    let addr = served.addr;

    let mut certified = Client::new(tls::channel(rt, addr, Some(tls::CLIENT)).unwrap());
    let seq = served.commit(&mut certified);
    assert_eq!(served.stats(&mut certified).manifest_seq, seq);

    // No certificate: the handshake ends, and every call is refused. A `Put` that sends nothing is answered too.
    let mut bare = tls::client(rt, addr);
    let refused = rt
        .within(LIMIT, bare.stats(proto::StatsRequest {}))
        .unwrap_err();
    assert_unauthenticated(&refused, "Stats");
    let refused = rt
        .within(LIMIT, bare.commit(proto::CommitRequest {}))
        .unwrap_err();
    assert_unauthenticated(&refused, "Commit");
    let (silent, stream) = fed::<proto::PutRequest>();
    let refused = rt.within(LIMIT, bare.put(stream)).unwrap_err();
    assert_unauthenticated(&refused, "Put");
    drop(silent);
    assert_eq!(served.stats(&mut certified).manifest_seq, seq);

    rt.block_on(async {
        for version in [&rustls::version::TLS12, &rustls::version::TLS13] {
            let peer = |identity| Peer {
                alpn: vec!["http/1.1"],
                only: Some(version),
                identity,
            };
            // A health check needs no certificate, and a certificate does not hinder one.
            for identity in [None, Some(tls::CLIENT)] {
                let mut stream = peer(identity).connect(addr).await.unwrap();
                assert_eq!(tls::get(&mut stream, "/livez").await, 200, "{identity:?}");
                assert_eq!(tls::get(&mut stream, "/readyz").await, 200, "{identity:?}");
            }
            for identity in REFUSED_CLIENTS {
                assert!(
                    is_served_nothing(addr, &peer(Some(identity))).await,
                    "{identity:?} under {version:?}"
                );
            }
        }
    });
    // The generated client with such a certificate: its connection fails, or its call does, by the transport and
    // not by a status of the service.
    for identity in REFUSED_CLIENTS {
        if let Ok(channel) = tls::channel(rt, addr, Some(identity)) {
            let mut client = Client::new(channel);
            let failed = rt
                .within(LIMIT, client.stats(proto::StatsRequest {}))
                .unwrap_err();
            assert_eq!(text(failed.metadata(), ERROR_CODE), None, "{failed:?}");
        }
    }
    // The failed handshakes left the server serving.
    assert!(served.commit(&mut certified) >= seq);
    drop((certified, bare));
    served.stop();
}

/// SPEC §12.3: with a key file and the clients' CAs a call needs both, the certificate and the key. Each one
/// alone is refused as a call with neither is. The health checks need neither.
#[test]
fn with_keys_and_a_client_ca_a_call_needs_both() {
    let served = Served::start_loaded(Load {
        security: mtls(true),
        ..Load::DEFAULT
    });
    let rt = &served.runtime;
    let addr = served.addr;
    let mut certified = Client::new(tls::channel(rt, addr, Some(tls::CLIENT)).unwrap());
    let mut bare = tls::client(rt, addr);
    let stats = || proto::StatsRequest {};

    rt.within(LIMIT, certified.stats(with_key(stats(), TEST_KEY)))
        .unwrap();
    let refused = rt.within(LIMIT, certified.stats(stats())).unwrap_err();
    assert_unauthenticated(&refused, "a certificate and no key");
    let refused = rt
        .within(LIMIT, certified.stats(with_key(stats(), UNKNOWN_TEST_KEY)))
        .unwrap_err();
    assert_unauthenticated(&refused, "a certificate and an unknown key");
    let refused = rt
        .within(LIMIT, bare.stats(with_key(stats(), TEST_KEY)))
        .unwrap_err();
    assert_unauthenticated(&refused, "a key and no certificate");
    let refused = rt.within(LIMIT, bare.stats(stats())).unwrap_err();
    assert_unauthenticated(&refused, "neither");

    rt.block_on(async {
        let mut probe = Peer {
            alpn: vec!["http/1.1"],
            ..Peer::default()
        }
        .connect(addr)
        .await
        .unwrap();
        assert_eq!(tls::get(&mut probe, "/livez").await, 200);
        assert_eq!(tls::get(&mut probe, "/readyz").await, 200);
    });
    drop((certified, bare));
    served.stop();
}

/// SPEC §12.3: every certificate of the clients' CA file is a trust anchor, whatever its extensions say. A file of
/// the TEST CA and of a TEST certificate that says it is no CA admits a client either of them signed; the TEST CA
/// alone does not admit the client the other signed.
#[test]
fn every_certificate_of_the_client_ca_file_is_a_trust_anchor() {
    let anchors = [tls::fixture(tls::CA), tls::fixture(tls::PLAIN_ANCHOR)].concat();
    let both = persia_server::Tls::with_client_ca(
        &tls::fixture(tls::SERVER.0),
        &tls::fixture(tls::SERVER.1),
        &anchors,
    )
    .unwrap();
    let served = Served::start_loaded(Load {
        security: Security {
            tls: Some(both),
            ..Security::NONE
        },
        ..Load::DEFAULT
    });
    for identity in [tls::CLIENT, tls::PLAIN_CLIENT] {
        let channel = tls::channel(&served.runtime, served.addr, Some(identity)).unwrap();
        let mut client = Client::new(channel);
        served.stats(&mut client);
    }
    served.stop();

    let served = Served::start_loaded(Load {
        security: mtls(false),
        ..Load::DEFAULT
    });
    let peer = Peer {
        alpn: vec!["http/1.1"],
        only: None,
        identity: Some(tls::PLAIN_CLIENT),
    };
    let refused = served
        .runtime
        .block_on(is_served_nothing(served.addr, &peer));
    assert!(refused, "a client of a certificate the file does not hold");
    served.stop();
}

/// How the second of two connections of one client was made: a full handshake, or a resumed session. The first
/// asks a health check and reads its answer, so the client has read the session tickets a server sends after a
/// TLS 1.3 handshake. The first may take a second round trip: this client offers a key share of P-384, its library's
/// first group, and the server takes X25519; the client remembers that for the second.
async fn second_handshake(addr: SocketAddr, peer: &Peer) -> rustls::HandshakeKind {
    let connector = peer.connector();
    let mut first = Peer::connect_by(&connector, addr).await.unwrap();
    let kind = first.get_ref().1.handshake_kind().unwrap();
    assert_ne!(kind, rustls::HandshakeKind::Resumed);
    assert_eq!(tls::get(&mut first, "/livez").await, 200);
    drop(first);
    let mut second = Peer::connect_by(&connector, addr).await.unwrap();
    assert_eq!(tls::get(&mut second, "/livez").await, 200);
    second.get_ref().1.handshake_kind().unwrap()
}

/// SPEC §12.3: with a client CA the server resumes no TLS session, so every connection's certificate is verified
/// at its own handshake. Without one it does resume, which is what shows that this client asks for it.
#[test]
fn with_a_client_ca_no_session_is_resumed() {
    for (security, identity, expected) in [
        (tls_only(), None, rustls::HandshakeKind::Resumed),
        (mtls(false), Some(tls::CLIENT), rustls::HandshakeKind::Full),
        (mtls(false), None, rustls::HandshakeKind::Full),
    ] {
        let served = Served::start_loaded(Load {
            security,
            ..Load::DEFAULT
        });
        for version in [&rustls::version::TLS12, &rustls::version::TLS13] {
            let peer = Peer {
                alpn: vec!["http/1.1"],
                only: Some(version),
                identity,
            };
            let second = served
                .runtime
                .within(LIMIT, second_handshake(served.addr, &peer));
            assert_eq!(second, expected, "{identity:?} under {version:?}");
        }
        served.stop();
    }
}

/// SPEC §12.3 "What authentication bounds" (ROADMAP 13.0.53): where a client certificate is all the server asks for,
/// a peer has authenticated once its handshake has verified one, before any call. Its connection is kept at the
/// limit, idle as it is; one with no certificate gives its place to the next. Where a key is asked for too, the
/// certificate alone keeps nothing.
#[test]
fn a_connection_with_a_certificate_is_kept_at_the_limit_before_its_first_call() {
    use tokio::time::timeout;

    const REPLACED: Duration = Duration::from_secs(10);

    for keys in [false, true] {
        let served = Served::start_loaded(Load {
            max_connections: 2,
            security: mtls(keys),
            ..Load::DEFAULT
        });
        let rt = &served.runtime;
        let addr = served.addr;
        let certified = Peer {
            identity: Some(tls::CLIENT),
            ..Peer::default()
        };
        rt.block_on(async {
            let mut kept = certified.connect(addr).await.unwrap();
            // The answer shows that the server has verified the certificate: a TLS 1.3 client ends its own side first.
            assert_eq!(tls::get(&mut kept, "/livez").await, 200);
            let mut others = Vec::new();
            for _ in 0..5 {
                let mut attempts = 0..5;
                let other = loop {
                    let mut other = Peer::default().connect(addr).await.unwrap();
                    assert_eq!(tls::get(&mut other, "/livez").await, 200);
                    // An answer on a connection of the reserve ends it, which is what this one is when a machine
                    // stalls for the 100 ms it waits for its place.
                    let ended = tls::until_closed(&mut other);
                    if timeout(Duration::from_millis(100), ended).await.is_err() {
                        break other;
                    }
                    attempts.next().expect("no connection was replaced");
                };
                others.push(other);
            }
            // Two are open at the end: the certified one and the last, or the last two.
            let open = others.split_off(if keys { 3 } else { 4 });
            // The transport ends an idle HTTP/1.1 connection by itself after 30 seconds: that is not this.
            for mut other in others {
                timeout(REPLACED, tls::until_closed(&mut other))
                    .await
                    .expect("replaced");
            }
            if keys {
                timeout(REPLACED, tls::until_closed(&mut kept))
                    .await
                    .expect("replaced: it sent no key");
            } else {
                assert_eq!(tls::get(&mut kept, "/livez").await, 200);
            }
            drop((kept, open));
        });
        served.stop();
    }
}
