//! Hostile input over the wire (SPEC §12.2 "Errors", "Request ids"): the server answers each with the status the
//! SPEC names, a message of at most 1024 bytes and a request id, and goes on serving.

use std::io::{Read as _, Write as _};
use std::pin::Pin;

use tonic::codegen::{Body as _, Service as _, http};
use tonic::transport::Channel;

use super::*;

const SERVICE: &str = "/persia.v1.PersiaService";
const INVALID: Option<&str> = Some("PERSIA_INVALID_ARGUMENT");

/// A status the service or the generated code made: it has a generated request id and a bounded message, and
/// its code, with the embedded code's name when `code` is one.
fn assert_status(status: &Status, grpc: Code, code: Option<&str>, context: &str) {
    assert_eq!(status.code(), grpc, "{context}: {status:?}");
    assert_eq!(error_code(status), code, "{context}: {status:?}");
    let id = request_id(status.metadata())
        .unwrap_or_else(|| panic!("{context}: no request id: {status:?}"));
    assert!(is_generated(&id), "{context}: {id:?}");
    let bytes = status.message().len();
    assert!(bytes <= 1024, "{context}: a message of {bytes} bytes");
}

/// A server and one connection to it: the generated client and, on the same connection, requests the generated
/// client would never send.
struct Session {
    server: Server,
    runtime: support::Runtime,
    channel: Channel,
    client: Client,
    dir: tempfile::TempDir,
}

impl Session {
    fn start(context: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let server = Server::start(&dir.path().join("app.persia"), context);
        let runtime = support::Runtime::new();
        let endpoint = Endpoint::from_shared(format!("http://{}", server.addr)).unwrap();
        let channel = runtime.within(LIMIT, endpoint.connect()).unwrap();
        let client = Client::new(channel.clone());
        Self {
            server,
            runtime,
            channel,
            client,
            dir,
        }
    }

    fn create(&mut self, schema_json: String) -> Result<u64, Status> {
        let request = proto::CreateCollectionRequest { schema_json };
        self.runtime
            .within(LIMIT, self.client.create_collection(request))
            .map(|created| created.into_inner().manifest_seq)
    }

    fn drop_collection(&mut self, name: &str) -> Result<u64, Status> {
        self.runtime
            .within(LIMIT, self.client.drop_collection(dropping(name)))
            .map(|dropped| dropped.into_inner().manifest_seq)
    }

    /// `Stats` with these `x-request-id` values, in this order.
    fn stats(&mut self, ids: &[String]) -> Result<tonic::Response<proto::StatsResponse>, Status> {
        self.runtime.within(LIMIT, self.client.stats(with_ids(ids)))
    }

    /// [`Session::stats`] on a connection of its own, which is closed again: for a request the transport may
    /// answer by ending the connection.
    fn stats_on_a_new_connection(
        &self,
        ids: &[String],
    ) -> Result<tonic::Response<proto::StatsResponse>, Status> {
        let mut client = self
            .runtime
            .within(LIMIT, connect(self.server.addr))
            .unwrap();
        self.runtime.within(LIMIT, client.stats(with_ids(ids)))
    }

    /// The status of `body` sent to `path` as it is.
    fn raw(&mut self, path: &str, body: String) -> Status {
        self.runtime
            .within(LIMIT, raw(&mut self.channel, path, body))
    }

    /// The status of `body` sent to a method of the service.
    fn call(&mut self, method: &str, body: String) -> Status {
        self.raw(&format!("{SERVICE}/{method}"), body)
    }

    /// The end of every scenario: the server never ended, it holds `names` and nothing else, it stops cleanly
    /// once the connection is closed, and the file holds the same.
    fn finish(self, names: &[&str]) {
        let Self {
            mut server,
            runtime,
            channel,
            mut client,
            dir,
        } = self;
        assert!(server.is_running(), "{}", server.log());
        let listed = runtime
            .within(LIMIT, client.list_collections(listing(0)))
            .unwrap()
            .into_inner();
        assert_eq!(listed.names, names);
        drop((client, channel));
        drop(runtime);
        server.stop_cleanly("hostile");
        let path = dir.path().join("app.persia");
        assert_eq!(on_disk(&path).collection_names().unwrap(), names);
    }
}

/// A `Stats` request with these `x-request-id` values.
fn with_ids(ids: &[String]) -> tonic::Request<proto::StatsRequest> {
    let mut request = tonic::Request::new(proto::StatsRequest {});
    for id in ids {
        request
            .metadata_mut()
            .append(REQUEST_ID, id.parse().unwrap());
    }
    request
}

/// A schema with `count` text fields, named `name`.
fn with_fields(name: &str, count: usize) -> String {
    let fields: Vec<String> = (0..count)
        .map(|n| format!(r#""f{n}": {{"type": "text"}}"#))
        .collect();
    format!(
        r#"{{"name": "{name}", "fields": {{{}}}}}"#,
        fields.join(", ")
    )
}

/// A schema with no fields whose name is `name`, as JSON text: the escapes in `name` are JSON's.
fn with_name(name: &str) -> String {
    format!(r#"{{"name": "{name}", "fields": {{}}}}"#)
}

#[test]
fn hostile_schemas_are_refused_with_the_specs_status() {
    let mut session = Session::start("schemas");

    // Above the server's maximum message size, 17 MiB (SPEC §12.2 "Message sizes"): refused before the service
    // sees it, without an embedded code. The number is written out: a test that named the server's constant
    // would follow a change of it.
    let refused = session.create("x".repeat(17_825_792)).unwrap_err();
    assert_status(&refused, Code::OutOfRange, None, "17 MiB");

    let deep = format!(
        r#"{{"name": "deep", "fields": {}"#,
        r#"{"a": "#.repeat(500_000)
    );
    for (what, schema_json) in [
        // Under the maximum message size and over the schema's own 4 MiB: the embedded refusal.
        ("5 MiB that is not a schema", "x".repeat(5 << 20)),
        ("3 MiB that is not JSON", "x".repeat(3 << 20)),
        ("2 MiB of open brackets", "[".repeat(2 << 20)),
        ("500 000 nested objects", deep),
        ("a NUL after the schema", with_name("nul") + "\0"),
        ("the same field 10 000 times", {
            let field = r#""f": {"type": "text"}"#;
            let fields = vec![field; 10_000].join(", ");
            format!(r#"{{"name": "twice", "fields": {{{fields}}}}}"#)
        }),
    ] {
        let refused = session.create(schema_json).unwrap_err();
        assert_status(&refused, Code::InvalidArgument, INVALID, what);
    }

    // The field limit (1024, `MAX_FIELDS`) is a limit, not an invalid argument; the limit itself is served.
    for count in [1025, 10_000] {
        let refused = session.create(with_fields("many", count)).unwrap_err();
        let limit = Some("PERSIA_LIMIT");
        assert_status(&refused, Code::ResourceExhausted, limit, "fields");
        assert_eq!(refused.message(), format!("{count} fields, at most 1024"));
    }
    session.create(with_fields("most", 1024)).unwrap();

    session.finish(&["most"]);
}

#[test]
fn hostile_names_are_refused_with_the_specs_status() {
    let mut session = Session::start("names");
    let long = "n".repeat(100_000);
    let wide = "\u{e9}".repeat(3000);
    let longest = "n".repeat(64);

    // In a schema: a NUL, a slash, dots, a space, a line break, a quote, letters outside a-z, a digit or a dash
    // first, 65 bytes, 100 000 bytes, and 6000 bytes of a two-byte character.
    for name in [
        "a\\u0000b",
        "a/b",
        "../etc/passwd",
        "..",
        ".",
        "",
        " ",
        "a b",
        "a\\nb",
        "a\\\"b",
        "A",
        "\u{e9}",
        "\u{202e}txt",
        "0a",
        "-a",
        &format!("{longest}n"),
        &long,
        &wide,
    ] {
        let context: String = name.chars().take(24).collect();
        let refused = session.create(with_name(name)).unwrap_err();
        assert_status(&refused, Code::InvalidArgument, INVALID, &context);
        // A message that names a long input is cut to 1024 bytes at a character boundary, and marked.
        if name.len() > 1024 {
            assert!(refused.message().len() > 1000, "{refused:?}");
            assert!(refused.message().ends_with('…'), "{refused:?}");
        }
    }
    // The longest name there is.
    session.create(with_name(&longest)).unwrap();

    // To `DropCollection`, as they are (no JSON around them), and one of 3 MiB: none is a collection.
    let huge = "n".repeat(3 << 20);
    for name in [
        "a\0b",
        "a/b",
        "../etc/passwd",
        "..",
        "",
        "a\nb",
        "\u{202e}txt",
        &long,
        &wide,
        &huge,
    ] {
        let context: String = name.chars().take(24).collect();
        let refused = session.drop_collection(name).unwrap_err();
        let not_found = Some("PERSIA_NOT_FOUND");
        assert_status(&refused, Code::NotFound, not_found, &context);
        if name.len() > 1024 {
            assert!(refused.message().ends_with('…'), "{refused:?}");
        }
    }

    session.finish(&[longest.as_str()]);
}

#[test]
fn hostile_request_ids_are_replaced_or_refused_by_the_transport_and_the_server_goes_on() {
    let mut session = Session::start("request ids");
    let id_of =
        |answer: tonic::Response<proto::StatsResponse>| request_id(answer.metadata()).unwrap();

    // 10 KiB of id: replaced, and the call is served.
    let answer = session.stats(&["i".repeat(10 << 10)]).unwrap();
    assert!(is_generated(&id_of(answer)));

    // 200 ids: the first is the call's, and the response carries one.
    let mut ids: Vec<String> = (0..200).map(|n| format!("id-{n}")).collect();
    let answer = session.stats(&ids).unwrap();
    assert_eq!(id_of(answer), "id-0");
    // The first breaks the rule: it is replaced, not passed over for the second.
    ids.insert(0, "not valid".to_owned());
    let answer = session.stats(&ids).unwrap();
    assert!(is_generated(&id_of(answer)));

    // Headers above what the transport takes (16 KiB of header list by default; ROADMAP 13.0.12 states the
    // limits, the size of the request headers among them): the transport refuses the request or the connection before the service, so the SPEC names no
    // status. The call ends, and the server serves the next one. Each is sent on a connection of its own, as the
    // transport may end the connection with it.
    let many: Vec<String> = (0..200).map(|n| format!("{n:0>128}")).collect();
    for ids in [many, vec!["i".repeat(20 << 10)], vec!["i".repeat(1 << 20)]] {
        let refused = session.stats_on_a_new_connection(&ids).unwrap_err();
        assert_eq!(error_code(&refused), None, "{refused:?}");
        let answer = session.stats(&[]).unwrap();
        assert!(is_generated(&id_of(answer)));
    }

    session.finish(&[]);
}

/// One gRPC message as text: the compressed flag, the declared length, the payload. The body of [`raw`] is a
/// `String` (the one body type the test's dependencies let it send without the generated client), so each of the
/// five bytes before the payload must be below 0x80.
fn framed(compressed: u8, declared: u32, payload: &str) -> String {
    let mut bytes = vec![compressed];
    bytes.extend(declared.to_be_bytes());
    bytes.extend(payload.as_bytes());
    String::from_utf8(bytes).unwrap()
}

/// One message whose declared length is its payload's.
fn message(payload: &str) -> String {
    framed(0, u32::try_from(payload.len()).unwrap(), payload)
}

/// A request the generated client would never send: any path, any body. The answer is the call's gRPC status,
/// from the headers of a response that is only trailers, or from the trailers after the body.
async fn raw(channel: &mut Channel, path: &str, body: String) -> Status {
    std::future::poll_fn(|cx| channel.poll_ready(cx))
        .await
        .unwrap();
    let request = http::Request::builder()
        .method("POST")
        .uri(path)
        .header("content-type", "application/grpc")
        .header("te", "trailers")
        .body(tonic::body::Body::new(body))
        .unwrap();
    let (head, mut body) = channel.call(request).await.unwrap().into_parts();
    assert_eq!(head.status, http::StatusCode::OK, "{path}");
    if let Some(status) = Status::from_header_map(&head.headers) {
        return status;
    }
    loop {
        let frame = std::future::poll_fn(|cx| Pin::new(&mut body).poll_frame(cx))
            .await
            .unwrap_or_else(|| panic!("{path}: the response ended without a status"))
            .unwrap();
        if let Some(trailers) = frame.trailers_ref() {
            let mut status = Status::from_header_map(trailers).unwrap();
            // The request id of a response with a body is in its headers.
            if let Some(id) = head.headers.get(REQUEST_ID) {
                let id = id.to_str().unwrap().parse().unwrap();
                status.metadata_mut().insert(REQUEST_ID, id);
            }
            return status;
        }
    }
}

#[test]
fn messages_that_do_not_decode_and_unknown_methods_get_tonics_status() {
    let mut session = Session::start("raw");

    // A message that does not decode: `INTERNAL`, from the generated code, without an embedded code.
    for (what, body) in [
        ("a wire type that does not exist", message("\x0f")),
        ("a field cut short", message("\x0a\x7f")),
        // Field 1, one byte long, holding the first byte of a two-byte character.
        ("a string that is not UTF-8", message("\x0a\x01\u{e9}")),
        (
            "the compressed flag with no encoding",
            framed(1, 2, "\x0a\x00"),
        ),
        ("a flag that is neither", framed(2, 2, "\x0a\x00")),
        ("fewer bytes than declared", framed(0, 100, "abc")),
        ("a header cut short", "\0\0\0".to_owned()),
        ("no message", String::new()),
        ("two messages", message("") + &message("")),
    ] {
        let status = session.call("CreateCollection", body);
        assert_status(&status, Code::Internal, None, what);
    }
    // A declared length above the maximum message size: `OUT_OF_RANGE`, with nothing read.
    let status = session.call("CreateCollection", framed(0, 0x7f7f_7f7f, "abc"));
    assert_status(&status, Code::OutOfRange, None, "2 GiB declared");

    // An unknown method, in the service and outside it: `UNIMPLEMENTED`, as a call not served yet.
    for path in [
        format!("{SERVICE}/Nope"),
        format!("{SERVICE}/"),
        "/other.Service/Commit".to_owned(),
        "/".to_owned(),
        format!("/{}", "p".repeat(8000)),
    ] {
        let status = session.raw(&path, message(""));
        assert_status(&status, Code::Unimplemented, None, &path);
    }
    let status = session.call("Put", message("\x0f"));
    assert_status(&status, Code::Unimplemented, None, "Put");

    session.finish(&[]);
}

/// Protobuf's own rules hold for the typed layer (SPEC §12.2): an unknown field is skipped, and the last
/// occurrence of a singular field is kept.
#[test]
fn protobufs_own_rules_hold_for_the_typed_layer() {
    let mut session = Session::start("protobuf");
    // Field 15, which no message has.
    let status = session.call("Commit", message("\x7a\x03abc"));
    assert_status(&status, Code::Ok, None, "an unknown field");

    for name in ["first", "last"] {
        let schema_json = format!(r#"{{"name":"{name}","fields":{{}}}}"#);
        let length = char::from(u8::try_from(schema_json.len()).unwrap());
        let body = message(&format!("\x0a{length}{schema_json}"));
        let status = session.call("CreateCollection", body);
        assert_status(&status, Code::Ok, None, name);
    }
    // `name` twice: the drop takes the last.
    let status = session.call("DropCollection", message("\x0a\x05first\x0a\x04last"));
    assert_status(&status, Code::Ok, None, "a name twice");

    session.finish(&["first"]);
}

/// Seeded noise, to every method: whatever it decodes to, the answer is a status with a request id, and a
/// failure is the caller's or the decoder's, never the server's.
#[test]
fn noise_to_every_method_is_answered_with_a_status() {
    let default = if cfg!(feature = "slow") { 5_000 } else { 400 };
    let calls = count("PERSIA_SYSTEM_NOISE", default);
    let seed = seed();
    let mut session = Session::start("noise");
    let methods = [
        "CreateCollection",
        "ListCollections",
        "DropCollection",
        "Put",
        "Delete",
        "Get",
        "Search",
        "PutBlob",
        "GetBlob",
        "Commit",
        "Stats",
    ];
    let mut rng = Rng::new(seed, 0x4015E);
    let mut codes: BTreeMap<String, usize> = BTreeMap::new();
    for n in 0..calls {
        let method = methods
            .get(usize::try_from(rng.below(11)).unwrap())
            .unwrap();
        let noise: String = (0..rng.below(48))
            .map(|_| char::from(u8::try_from(rng.below(128)).unwrap()))
            .collect();
        let status = session.call(method, message(&noise));
        let context = format!("seed {seed}, noise {n}: {method} {noise:?}");
        let code = error_code(&status);
        let (grpc, code) = match status.code() {
            // Noise is never a schema, nor the name of a collection.
            Code::Ok if !matches!(*method, "CreateCollection" | "DropCollection") => {
                (Code::Ok, None)
            }
            Code::InvalidArgument => (Code::InvalidArgument, INVALID),
            Code::NotFound => (Code::NotFound, Some("PERSIA_NOT_FOUND")),
            // `ListCollections` or `Get` with a `min_seq` the noise made up.
            Code::Aborted => (Code::Aborted, Some("PERSIA_CONFLICT")),
            Code::Unimplemented => (Code::Unimplemented, None),
            Code::Internal if code.is_none() => (Code::Internal, None),
            _ => panic!("{context}: {status:?}"),
        };
        assert_status(&status, grpc, code, &context);
        *codes.entry(format!("{grpc:?}")).or_default() += 1;
    }
    session.finish(&[]);
    println!("noise: seed {seed}, {calls} calls: {codes:?}");
}

/// Writes `bytes` to a new connection and reads until the server closes it. A write the server cut short is not
/// a failure; a connection the server keeps is. Returns how many bytes the server sent.
fn garbage(addr: SocketAddr, bytes: &[u8], context: &str) -> usize {
    let mut stream = std::net::TcpStream::connect(addr).unwrap();
    stream.set_read_timeout(Some(LIMIT)).unwrap();
    stream.set_write_timeout(Some(LIMIT)).unwrap();
    let _ = stream.write_all(bytes);
    let mut answer = Vec::new();
    if let Err(err) = stream.read_to_end(&mut answer) {
        let waited = matches!(
            err.kind(),
            std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
        );
        assert!(!waited, "{context}: the server keeps the connection: {err}");
    }
    answer.len()
}

/// Bytes that are not HTTP/2, or break its framing: the server closes the connection by itself, serves the
/// others, and none of them holds its stop.
#[test]
fn connections_that_do_not_speak_http2_are_closed() {
    let seed = seed();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");
    let mut server = Server::start(&path, "garbage");
    let preface = b"PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n";
    let mut rng = Rng::new(seed, 0x6A5B);
    let noise: Vec<u8> = (0..65_536)
        .map(|_| u8::try_from(rng.below(256)).unwrap())
        .collect();
    // A frame of 16 MiB, above the largest frame size, of a type that does not exist.
    let oversized = [&preface[..], &[0xff, 0xff, 0xff, 0xee, 0, 0, 0, 0, 1]].concat();
    // A SETTINGS frame whose length is not a multiple of six.
    let settings = [&preface[..], &[0, 0, 5, 4, 0, 0, 0, 0, 0, 1, 2, 3, 4, 5]].concat();
    // An empty SETTINGS frame, then HEADERS on stream 1 whose block is not HPACK.
    let headers = [
        &preface[..],
        &[0, 0, 0, 4, 0, 0, 0, 0, 0],
        &[0, 0, 4, 1, 5, 0, 0, 0, 1, 0xff, 0xff, 0xff, 0xff],
    ]
    .concat();
    let hello =
        b"\x16\x03\x01\x02\x00\x01\x00\x01\xfc\x03\x03aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    for (what, bytes) in [
        (
            "HTTP/1.1",
            &b"GET / HTTP/1.1\r\nHost: localhost\r\n\r\n"[..],
        ),
        ("a TLS hello", &hello[..]),
        ("64 KiB of noise", &noise),
        ("a frame above the largest size", &oversized),
        ("a SETTINGS frame of a wrong length", &settings),
        ("a header block that is not HPACK", &headers),
    ] {
        let context = format!("seed {seed}, {what}");
        garbage(server.addr, bytes, &context);
        assert!(server.is_running(), "{context}");
    }
    // Connections that come and go without a byte, or with one.
    for n in 0..200 {
        let mut stream = std::net::TcpStream::connect(server.addr).unwrap();
        if n % 2 == 0 {
            let _ = stream.write_all(b"P");
        }
    }

    {
        let runtime = support::Runtime::new();
        let mut client = runtime.client(server.addr);
        runtime
            .within(LIMIT, client.create_collection(named("after")))
            .unwrap();
    }
    server.stop_cleanly("garbage");
    assert_eq!(on_disk(&path).collection_names().unwrap(), ["after"]);
}
