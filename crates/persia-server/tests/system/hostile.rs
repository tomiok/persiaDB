//! Hostile input over the wire (SPEC §12.2 "Errors", "Request ids", "Message sizes"): the server answers each with
//! the status the SPEC names, a message of at most 1024 bytes and a request id, and goes on serving. For `Search`,
//! `PutBlob` and `GetBlob` (ROADMAP 13.0.6, 13.0.7), every case is followed by a `Stats` that must be answered.

use std::io::{Read as _, Write as _};

use tonic::transport::Channel;

use super::support::{framed, message, raw};
use super::*;

const SERVICE: &str = "/persia.v1.PersiaService";
const INVALID: Option<&str> = Some("PERSIA_INVALID_ARGUMENT");
const TOO_LARGE: Option<&str> = Some("PERSIA_LIMIT");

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

/// The refusal of a request message over the default request limit, 17 825 792 bytes (SPEC §12.2 "Message sizes";
/// ROADMAP 13.0.12): the service's own status, `RESOURCE_EXHAUSTED` with `PERSIA_LIMIT`, whose message names the
/// limit and its flag and not the length the message declared. The number is written out: a test that named the
/// server's constant would follow a change of it.
fn assert_oversize(status: &Status, context: &str) {
    assert_status(status, Code::ResourceExhausted, TOO_LARGE, context);
    assert_eq!(
        status.message(),
        "a request message longer than 17825792 bytes: the server reads at most that (--max-request-bytes)",
        "{context}"
    );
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

    /// `Put` of a stream of `messages` that then ends: the response's `manifest_seq`.
    fn put(&mut self, messages: Vec<proto::PutRequest>) -> Result<u64, Status> {
        put(&self.runtime, &mut self.client, messages)
    }

    /// The text `Get` returns for the document `id` of `collection`; nothing for an id that has no document.
    fn get(&mut self, collection: &str, id: &str) -> Result<Option<String>, Status> {
        get(&self.runtime, &mut self.client, collection, id)
    }

    fn delete(&mut self, collection: &str, id: &str) -> Result<u64, Status> {
        self.runtime
            .within(LIMIT, self.client.delete(deleting(collection, id)))
            .map(|deleted| deleted.into_inner().manifest_seq)
    }

    fn commit(&mut self) -> u64 {
        let commit = self.client.commit(proto::CommitRequest {});
        let committed = self.runtime.within(LIMIT, commit).unwrap();
        committed.into_inner().manifest_seq
    }

    /// The response JSON of a `Search` of `collection` with the request `request_json`.
    fn search(&mut self, collection: &str, request_json: &str) -> Result<String, Status> {
        search(&self.runtime, &mut self.client, collection, request_json)
    }

    fn put_blob(
        &mut self,
        request: proto::PutBlobRequest,
    ) -> Result<proto::PutBlobResponse, Status> {
        put_blob(&self.runtime, &mut self.client, request)
    }

    /// The bytes `GetBlob` returns for `request`, which may hold any reference or none.
    fn get_blob(&mut self, request: proto::GetBlobRequest) -> Result<Vec<u8>, Status> {
        self.runtime
            .within(LIMIT, self.client.get_blob(request))
            .map(|got| got.into_inner().data)
    }

    /// The server still answers `Stats`, on the connection that carried the hostile request: what every case of
    /// the scenarios of `Search` and of the blob calls ends with.
    #[track_caller]
    fn assert_serving(&mut self, context: &str) {
        if let Err(status) = self.stats(&[]) {
            panic!("{context}: no Stats after it: {status:?}");
        }
    }

    /// The end of every scenario: the server never ended, it holds `names` and nothing else, it stops cleanly
    /// once the connection is closed, and the file holds the same.
    fn finish(self, names: &[&str]) {
        self.finish_holding(names, &[]);
    }

    /// [`Session::finish`], for a scenario that put documents: after the stop the file also holds each of
    /// `documents`, a collection and the id of a document with no fields.
    fn finish_holding(self, names: &[&str], documents: &[(&str, &str)]) {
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
        let found = on_disk(&dir.path().join("app.persia"));
        assert_eq!(found.collection_names().unwrap(), names);
        for (collection, id) in documents {
            let text = found.collection(collection).unwrap().get_json(id).unwrap();
            assert_eq!(text, Some(bare(id)), "{id:?} of {collection:?} in the file");
        }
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

    // Above the server's default request limit, 17 MiB (SPEC §12.2 "Message sizes"): refused for the message's
    // size before its handler sees it, with the service's own status. The number is written out: a test that
    // named the server's constant would follow a change of it.
    let refused = session.create("x".repeat(17_825_792)).unwrap_err();
    assert_oversize(&refused, "17 MiB");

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
    // A declared length above the request limit: the refusal of the message's size, with nothing read. Its
    // message names the limit, not the 2 GiB the prefix declared.
    let status = session.call("CreateCollection", framed(0, 0x7f7f_7f7f, "abc"));
    assert_oversize(&status, "2 GiB declared");
    assert!(!status.message().contains("2139062143"), "{status}");

    // An unknown method, in the service and outside it: `UNIMPLEMENTED`, which no call of the protocol answers.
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
    // `Put` is served (ROADMAP 13.0.5): a first message that does not decode ends the stream with tonic's status,
    // unchanged, and the count of what the stream put, which is nothing.
    let status = session.call("Put", message("\x0f"));
    assert_status(&status, Code::Internal, None, "Put");
    assert_eq!(put_count(&status), Some("0"), "{status:?}");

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
            // Noise is never a schema, nor the name of a collection that exists, and a `Put` message with no
            // document is refused: only the calls that name nothing succeed, and `PutBlob` (ROADMAP 13.0.7),
            // whose noise is a blob when it decodes to bytes with a `mime` and annotations the store takes.
            Code::Ok if matches!(*method, "ListCollections" | "Commit" | "Stats" | "PutBlob") => {
                (Code::Ok, None)
            }
            // Among the others: a `PutBlob` whose `mime`, annotations or expected id the noise broke, and a
            // `GetBlob` with no reference or one that is not a reference. Noise is shorter than a blob id, so no
            // `GetBlob` reaches the read: none is answered `OK`, and none is over the blob cap.
            Code::InvalidArgument => (Code::InvalidArgument, INVALID),
            // `Search` is served (ROADMAP 13.0.6): noise names no collection that exists.
            Code::NotFound if !matches!(*method, "PutBlob" | "GetBlob") => {
                (Code::NotFound, Some("PERSIA_NOT_FOUND"))
            }
            // A read with a `min_seq` the noise made up: `min_seq` is checked first.
            Code::Aborted
                if matches!(*method, "ListCollections" | "Get" | "Search" | "GetBlob") =>
            {
                (Code::Aborted, Some("PERSIA_CONFLICT"))
            }
            Code::Internal if code.is_none() => (Code::Internal, None),
            // No call of the protocol answers `UNIMPLEMENTED` any more: every one is served.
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

/// Bytes that are not HTTP/2, or break its framing, and an HTTP/1 request that is no health check: the server
/// closes the connection by itself, serves the others, and none of them holds its stop.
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
        // HTTP/1 is spoken since the health checks (SPEC §12.2 "Health"): the request is answered, and the
        // connection closed because the request asks for that. Without `Connection: close` the server keeps it for
        // the next request, for the transport's 30 seconds.
        (
            "HTTP/1.1",
            &b"GET / HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n"[..],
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

/// A `PutRequest` by hand, for [`raw`]: the collection and one document, each a tag, a length and the text. Both
/// lengths are below 0x80, one byte each, so the message stays text.
fn put_by_hand(collection: &str, document: &str) -> String {
    let length = |text: &str| {
        let length = u8::try_from(text.len()).unwrap();
        assert!(length < 0x80, "{text:?}");
        char::from(length)
    };
    format!(
        "\x0a{}{collection}\x12{}{document}",
        length(collection),
        length(document)
    )
}

/// Bytes that break the framing of a `Put` stream after one whole message (SPEC §12.2 "Errors"): tonic's status
/// for the stream reaches the handler, which returns it with its code unchanged, no `persia-error-code`, and the
/// count of what the stream put before it, the first message's one document, which stays put. A prefix that
/// declares more than the request limit is the one that leaves as the service's own refusal, `RESOURCE_EXHAUSTED`
/// with `PERSIA_LIMIT`, with the same count (SPEC §12.2 "Message sizes").
#[test]
fn put_messages_that_break_the_framing_end_the_stream_with_its_count() {
    let mut session = Session::start("framing");
    session.create(with_name("notes")).unwrap();
    for (id, what, broken, code, name) in [
        (
            "a",
            // One byte above the default request limit, 17 825 792 (SPEC §12.2 "Message sizes"), written out.
            "a prefix that declares 17 825 793 bytes",
            framed(0, 17_825_793, ""),
            Code::ResourceExhausted,
            TOO_LARGE,
        ),
        (
            "b",
            "fewer bytes than declared",
            framed(0, 100, "abc"),
            Code::Internal,
            None,
        ),
        (
            "c",
            "the compressed flag with no encoding",
            framed(1, 2, "\x0a\x00"),
            Code::Internal,
            None,
        ),
    ] {
        let whole = message(&put_by_hand("notes", &bare(id)));
        let status = session.call("Put", whole + &broken);
        assert_status(&status, code, name, what);
        if name.is_some() {
            assert_oversize(&status, what);
        }
        assert_eq!(put_count(&status), Some("1"), "{what}: {status:?}");
        // The message before the broken one was put, and the connection serves the next call.
        assert_eq!(session.get("notes", id).unwrap(), Some(bare(id)), "{what}");
    }
    session.finish_holding(
        &["notes"],
        &[("notes", "a"), ("notes", "b"), ("notes", "c")],
    );
}

/// Texts that are no document: the ones a probe of part 33 read on the database's threads, where each was refused
/// as an invalid argument in under a millisecond.
fn texts_that_are_no_document() -> Vec<(&'static str, String)> {
    let unclosed = format!(r#"{{"id": "deep", "f": {}"#, r#"{"a": "#.repeat(500_000));
    let objects = format!(
        r#"{{"id": "deep", "f": {}1{}}}"#,
        r#"{"a": "#.repeat(100_000),
        "}".repeat(100_000)
    );
    let arrays = format!(
        r#"{{"id": "arr", "f": {}{}}}"#,
        "[".repeat(100_000),
        "]".repeat(100_000)
    );
    let twice = format!(
        r#"{{"id": "twice", {}}}"#,
        vec![r#""f": 1"#; 10_000].join(", ")
    );
    vec![
        ("2 MiB of open brackets", "[".repeat(2 << 20)),
        ("500 000 nested objects, unclosed", unclosed),
        ("100 000 nested objects, closed", objects),
        ("100 000 nested arrays, closed", arrays),
        ("3 MiB that is not JSON", "x".repeat(3 << 20)),
        ("a NUL after the document", bare("nul") + "\0"),
        ("the same key 10 000 times", twice),
    ]
}

/// Hostile documents and ids (SPEC §6.4.1, §12.2): a document that is no document of the collection is refused
/// whole with the embedded refusal's code, a bounded message and a count of nothing; `Delete` refuses the ids no
/// document can have; `Get` has no document for them, which is no error; and none of them ends the server.
#[test]
fn hostile_documents_and_ids_are_refused_with_the_specs_status() {
    let mut session = Session::start("documents");
    session.create(with_name("notes")).unwrap();
    let limit = Some("PERSIA_LIMIT");

    let mut refused: Vec<_> = texts_that_are_no_document()
        .into_iter()
        .map(|(what, document)| (what, document, Code::InvalidArgument, INVALID))
        .collect();
    // An id above 512 bytes is a limit, not an invalid text.
    refused.push((
        "an id of 513 bytes",
        bare(&"i".repeat(513)),
        Code::ResourceExhausted,
        limit,
    ));
    for (what, document, grpc, code) in refused {
        let message = putting("notes", vec![document]);
        let refused = session.put(vec![message]).unwrap_err();
        assert_status(&refused, grpc, code, what);
        assert_eq!(put_count(&refused), Some("0"), "{what}: {refused:?}");
    }

    // An id is 1 to 512 bytes of UTF-8 (SPEC §6.4.1), and a NUL is one of them: the document is put under it,
    // read back with the NUL as JSON escapes it, and deleted.
    let nul = r#"{"id":"a\u0000b"}"#;
    session
        .put(vec![putting("notes", vec![nul.to_owned()])])
        .unwrap();
    assert_eq!(session.get("notes", "a\0b").unwrap().as_deref(), Some(nul));
    session.delete("notes", "a\0b").unwrap();
    assert_eq!(session.get("notes", "a\0b").unwrap(), None);

    // The ids no document can have. `Delete` refuses them, an empty one as invalid and a long one as a limit, with
    // a message of at most 1024 bytes however long the id; `Get` has no document for them.
    session
        .put(vec![putting("notes", vec![bare("kept")])])
        .unwrap();
    let huge = "i".repeat(3 << 20);
    for (what, id, grpc, code) in [
        ("an empty id", "", Code::InvalidArgument, INVALID),
        (
            "an id of 513 bytes",
            &"i".repeat(513),
            Code::ResourceExhausted,
            limit,
        ),
        (
            "an id of 3 MiB",
            huge.as_str(),
            Code::ResourceExhausted,
            limit,
        ),
    ] {
        let refused = session.delete("notes", id).unwrap_err();
        assert_status(&refused, grpc, code, what);
        assert_eq!(session.get("notes", id).unwrap(), None, "{what}");
    }
    assert_eq!(session.get("notes", "kept").unwrap(), Some(bare("kept")));

    session.finish_holding(&["notes"], &[("notes", "kept")]);
}

/// What a `PutRequest`, a `DeleteRequest` or a `GetRequest` of the collection `notes` adds to one document or id of
/// 2 MiB to 256 MiB, in bytes: 7 for the collection (a tag, a length and `notes`), then a tag and a four-byte
/// length. The test below measures one such message, which checks this number.
const AROUND_ONE_TEXT: usize = 12;

/// A message one byte above the default request limit (SPEC §12.2 "Message sizes": 17 825 792 bytes, written out)
/// is refused from its declared length, for the `Put` stream as for the unary calls, with the service's own status,
/// `RESOURCE_EXHAUSTED` with `PERSIA_LIMIT`; the `Put` status carries its count, which is nothing. The same
/// connection is served afterwards.
#[test]
fn oversize_documents_are_refused_and_the_server_goes_on() {
    let mut session = Session::start("oversize");
    session.create(with_name("notes")).unwrap();
    let seq = session.stats(&[]).unwrap().into_inner().manifest_seq;

    // No message here is read, so its text is no document and no id: only its length counts.
    let text = "x".repeat(17_825_793 - AROUND_ONE_TEXT);
    let measured = persia_proto::encoded_len(&persia_proto::v1::DeleteRequest {
        collection: "notes".to_owned(),
        id: text.clone(),
    });
    assert_eq!(measured, 17_825_793);
    let deleting = session.delete("notes", &text).unwrap_err();
    let getting = session.get("notes", &text).unwrap_err();
    let putting = session.put(vec![putting("notes", vec![text])]).unwrap_err();
    for (call, status) in [("Put", &putting), ("Delete", &deleting), ("Get", &getting)] {
        // The limit and its flag, and not the length the message declared.
        assert_oversize(status, call);
        assert!(!status.message().contains("17825793"), "{call}: {status}");
    }
    assert_eq!(put_count(&putting), Some("0"), "{putting:?}");
    // Only the `Put` handler counts: a unary call that the transport refused never reached the service.
    assert_eq!(put_count(&deleting), None, "{deleting:?}");
    assert_eq!(put_count(&getting), None, "{getting:?}");

    // The server goes on, on the same connection, and nothing was written or committed.
    assert_eq!(session.stats(&[]).unwrap().into_inner().manifest_seq, seq);
    session.put(vec![putting_after()]).unwrap();
    assert_eq!(session.get("notes", "after").unwrap(), Some(bare("after")));

    session.finish_holding(&["notes"], &[("notes", "after")]);
}

/// The one document the oversize scenario puts once its refusals are read.
fn putting_after() -> proto::PutRequest {
    putting("notes", vec![bare("after")])
}

/// The answer of a call made beside the open streams, which must be one.
fn served<T>(answer: Result<T, Status>, context: &str) -> T {
    answer.unwrap_or_else(|status| panic!("{context}: a call beside the open streams: {status:?}"))
}

/// `Put` streams that their clients never end, and never feed (SPEC §12.2 "Load", "The stop"): each holds only
/// itself. One connection has 100 open streams, 50 of which sent one message; 20 more connections have one silent
/// stream each. Meanwhile another connection's calls are answered, writes among them: a stream between two
/// messages holds no permit of the write gate. And the stop does not wait for them: the server answers every open
/// stream and exits 0 with no warning, so no time is asserted, and the 50 messages are in the file.
///
/// Each stream is idle at the stop, so the answer expected is the service's, `PERSIA_CLOSED` with the stream's
/// count; a status the transport made in its place carries nothing of the service's. The test prints how many of
/// each it read.
#[test]
fn put_streams_that_never_end_or_never_send_hold_only_themselves() {
    let context = "open streams";
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");
    let server = Server::start(&path, context);
    let addr = server.addr;
    // The connection of the calls that must be answered, on a runtime that runs only inside its calls: it is closed
    // before the signal.
    let runtime = support::Runtime::new();
    let mut client = runtime.client(addr);
    runtime
        .within(LIMIT, client.create_collection(named("notes")))
        .unwrap_or_else(|status| panic!("{context}: {status:?}"));

    // The open streams, on threads of their own: their connections answer the server's shutdown while this thread
    // waits for the exit. Every sender is kept to the end: no client ends its stream.
    let streams = clients_runtime();
    let mut senders = Vec::new();
    // Each call, with the count its status must carry: the documents of the message it sent, if it sent one.
    let mut calls = Vec::new();
    let one = streams.block_on(connect(addr)).unwrap();
    for n in 0..100 {
        let (sender, stream) = support::fed();
        let mut client = one.clone();
        let call = streams.spawn(async move { client.put(stream).await });
        if n % 2 == 0 {
            let document = bare(&format!("d{n}"));
            sender.send(putting("notes", vec![document])).unwrap();
            calls.push(("1", call));
        } else {
            calls.push(("0", call));
        }
        senders.push(sender);
    }
    drop(one);
    for _ in 0..20 {
        let (sender, stream) = support::fed();
        let mut client = streams.block_on(connect(addr)).unwrap();
        let call = streams.spawn(async move { client.put(stream).await });
        calls.push(("0", call));
        senders.push(sender);
    }

    // The 50 messages are put: read on the other connection, since a stream acknowledges no message alone.
    for n in (0..100).step_by(2) {
        wait_for_the_document(&runtime, &mut client, "notes", &format!("d{n}"), context);
    }
    // With the streams open, 50 calls on the other connection are answered: writes, reads and commits.
    for n in 0..10 {
        let id = format!("other{n}");
        let message = putting("notes", vec![bare(&id)]);
        served(put(&runtime, &mut client, vec![message]), context);
        let found = served(get(&runtime, &mut client, "notes", &id), context);
        assert_eq!(found, Some(bare(&id)), "{context}");
        let commit = client.commit(proto::CommitRequest {});
        served(runtime.within(LIMIT, commit), context);
        let delete = client.delete(deleting("notes", &id));
        served(runtime.within(LIMIT, delete), context);
        let stats = client.stats(proto::StatsRequest {});
        served(runtime.within(LIMIT, stats), context);
    }
    drop(client);
    drop(runtime);

    server.stop_cleanly(context);
    let mut endings: BTreeMap<&str, usize> = BTreeMap::new();
    for (count, call) in calls {
        let status = streams
            .block_on(async { tokio::time::timeout(LIMIT, call).await })
            .unwrap_or_else(|_| panic!("{context}: a stream did not end with the server"))
            .unwrap()
            .expect_err("a stream that its client never ended was answered with a response");
        *endings
            .entry(assert_ended_by_the_stop(&status, count, context))
            .or_default() += 1;
    }
    drop(senders);

    let found = on_disk(&path);
    let notes = found.collection("notes").unwrap();
    for n in (0..100).step_by(2) {
        let id = format!("d{n}");
        assert_eq!(notes.get_json(&id).unwrap(), Some(bare(&id)), "{context}");
    }
    println!("hostile: {context}: exit 0 with no warning; 120 streams ended with {endings:?}");
}

/// The create of a collection to search and to page: a text field, a keyword and a number to sort by.
fn searched(name: &str) -> String {
    format!(
        r#"{{"name": "{name}", "fields": {{"title": {{"type": "text"}}, "brand": {{"type": "keyword"}}, "rank": {{"type": "i64"}}}}}}"#
    )
}

/// Documents `first..last` of a [`searched`] collection: every title holds "red shoe", and `rank` is the number.
fn shoes(first: usize, last: usize) -> Vec<String> {
    let shoe = |n| {
        format!(
            r#"{{"id": "d{n:03}", "title": "red shoe number {n}", "brand": "acme", "rank": {n}}}"#
        )
    };
    (first..last).map(shoe).collect()
}

/// How long the server leaves a memtable that is not empty without a write before it flushes and commits it by
/// itself (SPEC §8.2: the engine's `FlushPolicy::DEFAULT_IDLE`). The binary has no flag for it.
const IDLE_FLUSH: Duration = Duration::from_secs(10);

/// A session whose collections `notes` and `other` hold the same 40 [`shoes`]: 30 committed, so in a segment, and
/// 10 put after the commit, so in the memtable. A cursor names one or the other (SPEC §7.4).
///
/// The 10 are not committed, so the server commits them by itself once they have sat for [`IDLE_FLUSH`], which
/// raises the committed seq and makes every cursor taken before it stale (SPEC §12.2 "Cursors"). The second value
/// is a time before the last put was sent, so before the server counts the memtable as idle: until
/// [`IDLE_FLUSH`] has passed since it, that commit cannot have happened.
fn start_searched(context: &str) -> (Session, Instant) {
    let mut session = Session::start(context);
    for name in ["notes", "other"] {
        session.create(searched(name)).unwrap();
    }
    let both = |first, last| {
        vec![
            putting("notes", shoes(first, last)),
            putting("other", shoes(first, last)),
        ]
    };
    session.put(both(0, 30)).unwrap();
    session.commit();
    let before_the_last_put = Instant::now();
    session.put(both(30, 40)).unwrap();
    (session, before_the_last_put)
}

/// Hostile search requests (SPEC §12.2 `Search` and "Message sizes", §7.1.4), to the binary: text that is no
/// request, nested as deep as its megabyte allows, over the megabyte, and over the maximum message size. Each is
/// refused with the code the SPEC names, a message of at most 1024 bytes and a request id; after each the server
/// answers `Stats` on the same connection; and at the end the same search is answered as before, nothing was
/// committed, and the server stops cleanly. The codes one by one, with the embedded messages, are the in-process
/// test `search_refusals_map_to_their_codes`: here the requests are the ones that could end a process (a parser
/// that recurses, a text that is copied whole into a message) and the process is the real one.
///
/// "Nothing was committed" is the seq at the end against the seq at the start, so the test commits its documents
/// first: the server commits by itself a memtable that sat for 10 seconds, and the requests here, megabytes each,
/// can take longer than that on a loaded machine. With every memtable empty the server has nothing to commit on
/// its own: no flush is due for an empty memtable, the two small segments of each collection are fewer than a
/// merge takes (8 of one tier) and hold no deleted document, and the file has far less dead space than a container
/// compaction starts at (1 MiB). Read from the engine (`CommitPolicy::due`, `MergePolicy`, `compact_if_due`).
#[test]
fn hostile_search_requests_are_refused_with_the_specs_status() {
    let (mut session, _) = start_searched("searches");
    let flushed = session.commit();
    let good = r#"{"q": "red", "relax": false, "limit": 5}"#;
    let found = hit_ids(&session.search("notes", good).unwrap());
    assert_eq!(found.len(), 5);
    let seq = session.stats(&[]).unwrap().into_inner().manifest_seq;
    assert_eq!(
        seq, flushed,
        "a commit of the server's own after the test's"
    );

    // A request of exactly `bytes` bytes that is one in every other way.
    let sized = |bytes: usize| {
        let filler = bytes - r#"{"q": "", "relax": false}"#.len();
        format!(r#"{{"q": "{}", "relax": false}}"#, "a".repeat(filler))
    };
    let unclosed = format!(r#"{{"filter": {}"#, r#"{"not": "#.repeat(100_000));
    let arrays = format!(r#"{{"q": {}{}}}"#, "[".repeat(400_000), "]".repeat(400_000));
    let relax = format!(
        r#"{{"relax": {}1{}}}"#,
        r#"{"a": "#.repeat(100_000),
        "}".repeat(100_000)
    );
    let twice = format!("{{{}}}", vec![r#""q": "red""#; 50_000].join(", "));
    let digits = format!(r#"{{"q": "red", "limit": {}}}"#, "9".repeat(100_000));
    for (what, request_json) in [
        ("an empty text", String::new()),
        ("text that is not JSON", "not json".to_owned()),
        ("a NUL", "\0".to_owned()),
        ("a NUL after the request", format!("{good}\0")),
        (
            "a byte order mark before the request",
            format!("\u{feff}{good}"),
        ),
        ("two requests", format!("{good}{good}")),
        (
            "half of a surrogate pair in q",
            r#"{"q": "\ud800"}"#.to_owned(),
        ),
        ("1 MiB of open brackets", "[".repeat(1 << 20)),
        ("400 000 nested arrays for q, closed", arrays),
        ("100 000 nested objects for relax, closed", relax),
        ("the same key 50 000 times", twice),
        ("a limit of 100 000 digits", digits),
        // Over the megabyte of a request's text (§7.1.4), in a message under the maximum message size.
        ("a request of 1 MiB and one byte", sized((1 << 20) + 1)),
        ("3 MiB that is not JSON", "x".repeat(3 << 20)),
        ("16 MiB of open brackets", "[".repeat(16 << 20)),
        // The longest message the server reads, 17 825 792 bytes: it reaches the service.
        (
            "a message of the maximum size",
            "x".repeat(17_825_792 - AROUND_ONE_TEXT),
        ),
    ] {
        let refused = session.search("notes", &request_json).unwrap_err();
        assert_status(&refused, Code::InvalidArgument, INVALID, what);
        session.assert_serving(what);
    }
    // The megabyte itself is a request: read, and run. Its `q` is one word of a megabyte, which the cut of the text
    // at 8 KiB would split and so leaves out (§7.1.1): no clause is left, the query matches every document, and the
    // response says that the text was cut. The page is the default one, 20 of the 40 documents.
    let longest = session.search("notes", &sized(1 << 20)).unwrap();
    assert_eq!(hit_ids(&longest).len(), 20);
    assert!(parsed(&longest)["query_truncated"].as_bool().unwrap());

    // A filter nested deeper than `max_depth`, 32 (§7.1.3): past a limit, which is not an invalid request.
    let deep = format!(
        r#"{{"relax": false, "filter": {}{{"exists": "title"}}{}}}"#,
        r#"{"not": "#.repeat(40),
        "}".repeat(40)
    );
    let refused = session.search("notes", &deep).unwrap_err();
    let limit = Some("PERSIA_LIMIT");
    assert_status(
        &refused,
        Code::ResourceExhausted,
        limit,
        "40 nested filters",
    );
    session.assert_serving("40 nested filters");
    // Nested past what the JSON reader admits too (§7.1.2: 126 arrays and objects), and never closed: the reader stops
    // at the first fault it meets, which is the nesting, so this is the same limit (§7.1.4, ROADMAP 13.0.32).
    let refused = session.search("notes", &unclosed).unwrap_err();
    assert_status(
        &refused,
        Code::ResourceExhausted,
        limit,
        "100 000 nested filters, unclosed",
    );
    session.assert_serving("100 000 nested filters, unclosed");

    // One byte above the default request limit: the refusal of the message's size, from the declared length, the
    // service's own status. A `SearchRequest` of the collection `notes` adds to its text what a `PutRequest` adds
    // to one document.
    let over = "x".repeat(17_825_793 - AROUND_ONE_TEXT);
    let refused = session.search("notes", &over).unwrap_err();
    drop(over);
    assert_oversize(&refused, "17 MiB and one byte");
    assert!(!refused.message().contains("17825793"), "{refused}");
    session.assert_serving("17 MiB and one byte");

    // The server goes on, on the same connection: the same search finds the same documents, and no refused request
    // wrote or committed anything.
    assert_eq!(hit_ids(&session.search("notes", good).unwrap()), found);
    assert_eq!(session.stats(&[]).unwrap().into_inner().manifest_seq, seq);
    session.finish(&["notes", "other"]);
}

/// The alphabet of base64url (RFC 4648 §5), the text form of a cursor token (SPEC §7.4).
const BASE64URL: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

/// `bytes` as base64url without padding.
fn base64url(bytes: &[u8]) -> String {
    let mut text = String::new();
    for group in bytes.chunks(3) {
        let mut padded = [0_u8; 3];
        for (to, from) in padded.iter_mut().zip(group) {
            *to = *from;
        }
        let [first, second, third] = padded.map(u32::from);
        let bits = first << 16 | second << 8 | third;
        // One character more than the group has bytes.
        for character in 0..=group.len() {
            let digit = usize::try_from((bits >> (18 - 6 * character)) & 0x3f).unwrap();
            text.push(char::from(*BASE64URL.get(digit).unwrap()));
        }
    }
    text
}

/// The bytes that `text` writes in base64url without padding. For a token the server made.
#[track_caller]
fn from_base64url(text: &str) -> Vec<u8> {
    let mut bytes = Vec::new();
    let (mut bits, mut held) = (0_u32, 0);
    for character in text.bytes() {
        let digit = BASE64URL.iter().position(|digit| *digit == character);
        bits = bits << 6 | u32::try_from(digit.unwrap()).unwrap();
        held += 6;
        if held >= 8 {
            held -= 8;
            bytes.push(u8::try_from(bits >> held).unwrap());
            bits &= (1 << held) - 1;
        }
    }
    bytes
}

/// CRC-32C (Castagnoli), bit by bit: the checksum that ends a cursor token (SPEC §7.4).
fn crc32c(bytes: &[u8]) -> u32 {
    let mut crc = !0_u32;
    for byte in bytes {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            crc = if crc & 1 == 1 {
                (crc >> 1) ^ 0x82F6_3B78
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

/// The token of a cursor whose bytes before the checksum are `body`: the checksum is right, whatever the body is.
fn token_of(body: &[u8]) -> String {
    let mut bytes = body.to_vec();
    bytes.extend(crc32c(body).to_le_bytes());
    base64url(&bytes)
}

/// The cursor tokens of a response's hits, in their order (SPEC §7.5.2).
#[track_caller]
fn cursors(response_json: &str) -> Vec<String> {
    let response = parsed(response_json);
    let hits = response.get("hits").unwrap().as_array().unwrap();
    hits.iter()
        .map(|hit| hit.get("cursor").unwrap().as_str().unwrap().to_owned())
        .collect()
}

/// The search the cursor scenario pages: sorted by a field, so that a cursor holds a sort value and a sort key.
const PAGED: &str = r#""q": "red shoe", "relax": false, "sort": [{"field": "rank"}], "limit": 7"#;

/// The request for the page of [`PAGED`] after `cursor`, a text that needs no JSON escape or is one already.
fn page_after(cursor: &str) -> String {
    format!(r#"{{{PAGED}, "search_after": "{cursor}"}}"#)
}

/// A page asked with a cursor that is none is refused as an invalid argument, and the server answers `Stats`.
#[track_caller]
fn assert_no_cursor(session: &mut Session, cursor: &str, what: &str) {
    match session.search("notes", &page_after(cursor)) {
        Ok(page) => panic!("{what}: a page for {cursor:?}: {page}"),
        Err(refused) => assert_status(&refused, Code::InvalidArgument, INVALID, what),
    }
    session.assert_serving(what);
}

/// A real cursor cut at every length, the cursor with each character changed to a drawn one, and random bytes: as
/// they are, behind the version byte, and behind it with the right checksum. None is a cursor.
fn assert_damaged_text_is_no_cursor(session: &mut Session, first: &str, seed: u64) {
    let mut rng = Rng::new(seed, 0x00C0_250A);
    let characters = first.len();
    for length in 1..characters {
        let cut: String = first.chars().take(length).collect();
        let what = format!("seed {seed}: the cursor cut to {length} of {characters} characters");
        assert_no_cursor(session, &cut, &what);
    }
    for at in 0..characters {
        let changed: String = first
            .bytes()
            .enumerate()
            .map(|(position, character)| {
                if position != at {
                    return char::from(character);
                }
                // One of the 63 other characters.
                let was = BASE64URL.iter().position(|digit| *digit == character);
                let drawn = (was.unwrap() + 1 + usize::try_from(rng.below(63)).unwrap()) % 64;
                char::from(*BASE64URL.get(drawn).unwrap())
            })
            .collect();
        assert_ne!(changed, first);
        let what = format!("seed {seed}: the cursor with character {at} changed: {changed}");
        assert_no_cursor(session, &changed, &what);
    }
    for n in 0..64 {
        let length = usize::try_from(rng.below(80)).unwrap();
        let noise = drawn_bytes(&mut rng, length);
        let versioned = [&[3][..], &noise].concat();
        for (kind, token) in [
            ("random bytes", base64url(&noise)),
            ("random bytes behind the version", base64url(&versioned)),
            ("random bytes with the right checksum", token_of(&versioned)),
        ] {
            let what = format!("seed {seed}, {n}: {kind}: {token}");
            assert_no_cursor(session, &token, &what);
        }
    }
}

/// A real cursor with a byte left over, with its last bytes cut, and with one byte damaged, all behind the right
/// checksum. The first two are refused; the last pages or is refused, and is refused when the damage is in what
/// ties the cursor to its search. How many of the last paged, and how many were refused.
fn assert_damaged_fields_page_or_are_refused(
    session: &mut Session,
    cursor: &str,
    seed: u64,
) -> (usize, usize) {
    let (mut paged, mut refused) = (0, 0);
    let bytes = from_base64url(cursor);
    let body = bytes.get(..bytes.len() - 4).unwrap();
    // Only one encoding is a cursor (§7.4): no byte left over, and no field cut short.
    let longer = [body, &[0][..]].concat();
    let what = format!("seed {seed}: a byte left over behind {cursor}");
    assert_no_cursor(session, &token_of(&longer), &what);
    for length in 0..body.len() {
        let what = format!("seed {seed}: the first {length} bytes of {cursor}");
        let cut = token_of(body.get(..length).unwrap());
        assert_no_cursor(session, &cut, &what);
    }
    for at in 0..body.len() {
        for mask in [0x01, 0x80, 0xff] {
            let mut damaged = body.to_vec();
            if let Some(byte) = damaged.get_mut(at) {
                *byte ^= mask;
            }
            let token = token_of(&damaged);
            let what = format!("seed {seed}: byte {at} of {cursor} xor {mask:#04x}: {token}");
            match session.search("notes", &page_after(&token)) {
                Ok(page) => {
                    // A page: a response that reads as one. Never for a cursor whose damage is in what ties it to
                    // its search: by the layout of §7.4, the version (byte 0), the snapshot's seq and the memtable
                    // view's version (bytes 2 to 17), the collection's name behind its length (bytes 18 to 23, for
                    // `notes`), and the request's fingerprint, the last eight bytes. Such a cursor is of another
                    // snapshot, view, collection or request, which is an error.
                    hit_ids(&page);
                    let tied = at == 0 || (2..24).contains(&at) || at + 8 >= body.len();
                    assert!(!tied, "{what}: a page for a cursor of another search");
                    paged += 1;
                }
                Err(status) => {
                    assert_status(&status, Code::InvalidArgument, INVALID, &what);
                    refused += 1;
                }
            }
            session.assert_serving(&what);
        }
    }
    (paged, refused)
}

/// The page after a real cursor of [`start_searched`]'s documents, or nothing when the cursor went stale because
/// the server committed the memtable by itself: the refusal is then the stale cursor's, `INVALID_ARGUMENT`, and it
/// is accepted only once [`IDLE_FLUSH`] has passed since `before_the_last_put`. Before that nothing can have made
/// the cursor stale, and a refusal fails the test.
#[track_caller]
fn page_unless_flushed(
    session: &mut Session,
    cursor: &str,
    before_the_last_put: Instant,
    what: &str,
) -> Option<String> {
    match session.search("notes", &page_after(cursor)) {
        Ok(page) => Some(page),
        Err(refused) => {
            // Read after the answer: the time only grows, and the commit came before the answer.
            let idle = before_the_last_put.elapsed();
            assert_status(&refused, Code::InvalidArgument, INVALID, what);
            assert!(
                idle >= IDLE_FLUSH,
                "{what}: a real cursor refused {idle:?} after the last put, before any idle flush: {refused:?}"
            );
            println!(
                "hostile cursors: {what}: refused as stale {idle:?} after the last put: the server's idle flush \
                 committed the memtable"
            );
            None
        }
    }
}

/// Hostile cursors (SPEC §7.4, §12.2 `Search`), to the binary. A token is text a client holds and sends back, so
/// the server reads whatever comes: text that is no token, a real token cut at every length, a real token with
/// each character changed, the token of another collection and of another request, and seeded random bytes, also
/// behind the right version byte and with the right checksum, which only the decoder of the fields can refuse.
/// Each is `INVALID_ARGUMENT`, and after each the server answers `Stats`.
///
/// The last part damages one byte of a real cursor and writes the right checksum behind it. The checksum finds
/// damage, not forgery (§7.4), so such a token may be another cursor of the same search, which pages: the answer
/// is a page or `INVALID_ARGUMENT`, never another status, and never a server that stopped answering. That is the
/// search's own handling of a location or a sort value that no search of this collection gave out (in a run of
/// this test, the 50 tokens that paged had their damage in the document's number or in the sort value, and the
/// other 229 were refused). A token whose damage is in what ties it to its search is refused.
///
/// The test checks its own codec first, against the tokens the server made: their first byte is the version, 3,
/// their last four bytes are the CRC-32C of the others, and writing them again gives the same text.
///
/// The documents of the memtable are left uncommitted, so that the test has cursors of the memtable; the server
/// commits them by itself once they sat for 10 seconds, and every real cursor is stale from then on. The test
/// does not assume that it ends before that: where a real cursor must page, a stale refusal is accepted once those
/// 10 seconds have passed since the last put, and only then ([`page_unless_flushed`]), and the run says so. In
/// such a run the damaged cursors that would have paged are refused too, which the last part allows.
#[test]
fn hostile_cursors_are_refused_or_page_and_the_server_goes_on() {
    let seed = seed();
    let (mut session, before_the_last_put) = start_searched("cursors");
    let top = format!("{{{PAGED}}}");
    // The hits around the thirtieth document: the cursors of the last ones of the segment and of the first ones of
    // the memtable.
    let around = format!(r#"{{{PAGED}, "offset": 26}}"#);
    let mut real = cursors(&session.search("notes", &top).unwrap());
    real.extend(cursors(&session.search("notes", &around).unwrap()));
    assert_eq!(real.len(), 14);
    for cursor in &real {
        // The control: each pages, and the test's codec reads it as the SPEC writes it.
        let control = format!("the control of {cursor}");
        if let Some(page) = page_unless_flushed(&mut session, cursor, before_the_last_put, &control)
        {
            assert!(!hit_ids(&page).is_empty(), "{cursor}");
        }
        let bytes = from_base64url(cursor);
        let (body, checksum) = bytes.split_at(bytes.len() - 4);
        assert_eq!(body.first(), Some(&3), "the version of {cursor}");
        assert_eq!(crc32c(body).to_le_bytes(), checksum, "{cursor}");
        assert_eq!(token_of(body), *cursor);
    }
    let first = real.first().unwrap().clone();
    let foreign = cursors(&session.search("other", &top).unwrap());
    let foreign = foreign.first().unwrap();
    assert_ne!(*foreign, first);

    // Text that is no token.
    let standard = first.replace('-', "+").replace('_', "/");
    for (what, cursor) in [
        ("an empty cursor", String::new()),
        ("text that is not base64url", "not a token".to_owned()),
        ("a cursor with padding", format!("{first}=")),
        ("a cursor with a space before it", format!(" {first}")),
        ("a cursor with a line break after it", format!("{first}\\n")),
        ("a cursor with a NUL after it", format!("{first}\\u0000")),
        ("a cursor twice", format!("{first}{first}")),
        ("a cursor of a megabyte", "A".repeat(1_000_000)),
        ("one character", "A".to_owned()),
        ("the cursor of another collection", foreign.clone()),
    ] {
        assert_no_cursor(&mut session, &cursor, what);
    }
    // In the standard alphabet, when that is another text.
    if standard != first {
        assert_no_cursor(&mut session, &standard, "the standard alphabet");
    }
    // The cursor of another request: the same collection and sort, another `q`.
    let another = format!(
        r#"{{"q": "shoe", "relax": false, "sort": [{{"field": "rank"}}], "limit": 7, "search_after": "{first}"}}"#
    );
    let refused = session.search("notes", &another).unwrap_err();
    assert_status(&refused, Code::InvalidArgument, INVALID, "another request");
    session.assert_serving("another request");

    // A real cursor cut at every length and with each character changed, and random bytes.
    assert_damaged_text_is_no_cursor(&mut session, &first, seed);

    // A real cursor of the segment and one of the memtable, each with a byte left over, with its last bytes cut,
    // and with one byte damaged, all behind the right checksum.
    let (mut paged, mut refused) = (0, 0);
    for cursor in [&first, real.last().unwrap()] {
        let (answered, turned_away) =
            assert_damaged_fields_page_or_are_refused(&mut session, cursor, seed);
        paged += answered;
        refused += turned_away;
    }

    // The real cursor still pages: nothing above wrote anything. Only the server's own commit of the memtable,
    // 10 seconds after the last put, can have made it stale.
    let still = "the real cursor after the hostile ones";
    if let Some(page) = page_unless_flushed(&mut session, &first, before_the_last_put, still) {
        assert_eq!(hit_ids(&page).len(), 7);
    }
    session.finish(&["notes", "other"]);
    let characters = first.len();
    println!(
        "hostile cursors: seed {seed}: a cursor of {characters} characters; of the cursors with one damaged byte \
         and the right checksum, {refused} were refused and {paged} paged"
    );
}

/// The SHA-256 of no bytes: the id of the empty blob (SPEC §9.1).
const EMPTY_ID: &str = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";

fn entry(key: &str, value: &str) -> proto::MetaEntry {
    proto::MetaEntry {
        key: key.to_owned(),
        value: value.to_owned(),
    }
}

/// `count` annotations under keys that differ.
fn entries(count: usize) -> Vec<proto::MetaEntry> {
    (0..count).map(|n| entry(&format!("k{n}"), "v")).collect()
}

/// A reference that is well formed and names no blob any database of these tests holds.
fn unknown() -> proto::BlobRef {
    proto::BlobRef {
        blob_id: "ab".repeat(32),
        size: 1000,
        mime: "image/png".to_owned(),
        chunk_size: 4 << 20,
        user_meta: Vec::new(),
    }
}

/// The reference the embedded API gives `data` with no option, taken on a database of its own: a blob's id, size
/// and chunk size depend on its bytes and its options alone (SPEC §9.2).
fn reference_of(data: &[u8]) -> proto::BlobRef {
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open(dir.path().join("twin.persia")).unwrap();
    let stored = db.put_blob(data, &persia::PutBlobOptions::new()).unwrap();
    db.close().unwrap();
    as_proto(&stored)
}

/// Hostile blob references (SPEC §12.2 `GetBlob`, §9.1), to the binary: ids that are no id, sizes and chunk sizes
/// no blob has, annotations and a `mime` outside their rules or as long as a message. Each is refused with the
/// code of its row of the SPEC's table, a message of at most 1024 bytes and a request id; after each the server
/// answers `Stats`. The table row by row, in its order and with its messages, is the in-process test
/// `get_blob_refusals_map_to_their_codes_in_the_specs_order`.
#[test]
fn hostile_blob_references_are_refused_with_the_specs_status() {
    let mut session = Session::start("references");
    for (what, reference) in references_outside_the_rules() {
        let refused = session.get_blob(getting_blob(&reference)).unwrap_err();
        assert_status(&refused, Code::InvalidArgument, INVALID, what);
        session.assert_serving(what);
    }
    hostile_blob_references_go_on(session);
}

/// The reference to no blob, changed.
fn with(change: &dyn Fn(&mut proto::BlobRef)) -> proto::BlobRef {
    let mut reference = unknown();
    change(&mut reference);
    reference
}

/// References that break a rule of a reference (SPEC §9.1): each is an invalid argument.
fn references_outside_the_rules() -> Vec<(&'static str, proto::BlobRef)> {
    vec![
        ("an empty id", with(&|r| r.blob_id.clear())),
        ("an id of 63 digits", with(&|r| r.blob_id = "a".repeat(63))),
        ("an id of 65 digits", with(&|r| r.blob_id = "a".repeat(65))),
        (
            "an id in upper case",
            with(&|r| r.blob_id = "AB".repeat(32)),
        ),
        (
            "an id with a digit that is not hex",
            with(&|r| r.blob_id = format!("g{}", "a".repeat(63))),
        ),
        (
            "an id that ends in a NUL",
            with(&|r| r.blob_id = format!("{}\0", "a".repeat(63))),
        ),
        (
            "an id of 64 bytes that are 63 characters",
            with(&|r| r.blob_id = format!("\u{e9}{}", "a".repeat(62))),
        ),
        (
            "a path for an id",
            with(&|r| r.blob_id = format!("{:/<64}", "../../etc/passwd")),
        ),
        ("an id of 1 MiB", with(&|r| r.blob_id = "a".repeat(1 << 20))),
        ("a size of 2^64 - 1", with(&|r| r.size = u64::MAX)),
        ("a chunk size of 0", with(&|r| r.chunk_size = 0)),
        (
            "a chunk size over 64 MiB",
            with(&|r| r.chunk_size = u32::MAX),
        ),
        (
            "a key twice",
            with(&|r| r.user_meta = vec![entry("k", "1"), entry("k", "2")]),
        ),
        ("an empty mime", with(&|r| r.mime.clear())),
        ("a mime of 256 bytes", with(&|r| r.mime = "m".repeat(256))),
        (
            "a mime with a NUL",
            with(&|r| r.mime = String::from("a/b\0")),
        ),
        ("a mime of 16 MiB", with(&|r| r.mime = "m".repeat(16 << 20))),
        (
            "an empty key",
            with(&|r| r.user_meta = vec![entry("", "v")]),
        ),
        (
            "a key of 129 bytes",
            with(&|r| r.user_meta = vec![entry(&"k".repeat(129), "v")]),
        ),
        (
            "a value of 1025 bytes",
            with(&|r| r.user_meta = vec![entry("k", &"v".repeat(1025))]),
        ),
    ]
}

/// Annotations the server refuses by itself, with the whole message of each refusal (SPEC §12.2; ADR-0079 item
/// 10): more than a blob may have, 32 (§9.1), counted before the server gathers them or looks at a key, so one key
/// 100 000 times answers the count; and a key of a megabyte given twice, which is named by its length and not sent
/// back.
fn annotations_the_server_refuses() -> [(&'static str, Vec<proto::MetaEntry>, &'static str); 4] {
    let megabyte = "k".repeat(1 << 20);
    let mut shared = entries(32);
    shared.push(entry("k0", "again"));
    [
        (
            "33 annotations",
            entries(33),
            "33 user_meta entries, at most 32 allowed",
        ),
        (
            "33 annotations under 32 keys",
            shared,
            "33 user_meta entries, at most 32 allowed",
        ),
        (
            "a key 100 000 times",
            vec![entry("k", "v"); 100_000],
            "100000 user_meta entries, at most 32 allowed",
        ),
        (
            "a key of 1 MiB twice",
            vec![entry(&megabyte, "1"), entry(&megabyte, "2")],
            "user_meta has a key of 1048576 bytes twice",
        ),
    ]
}

/// The rest of `hostile_blob_references_are_refused_with_the_specs_status`: no reference, too many annotations, a
/// size over the cap, references to no blob, and a held blob asked for with another size or chunk size.
fn hostile_blob_references_go_on(mut session: Session) {
    let limit = Some("PERSIA_LIMIT");
    // No reference at all.
    let none = proto::GetBlobRequest {
        blob_ref: None,
        min_seq: 0,
    };
    let refused = session.get_blob(none).unwrap_err();
    assert_status(&refused, Code::InvalidArgument, INVALID, "no reference");
    session.assert_serving("no reference");
    // More annotations than a blob may have, and a key of a megabyte twice: the server's own refusals.
    for (what, user_meta, message) in annotations_the_server_refuses() {
        let many = with(&|r| r.user_meta.clone_from(&user_meta));
        let refused = session.get_blob(getting_blob(&many)).unwrap_err();
        assert_status(&refused, Code::InvalidArgument, INVALID, what);
        assert_eq!(refused.message(), message, "{what}");
        session.assert_serving(what);
    }

    // A size over the blob cap, 16 777 216 bytes, is a limit, also for a blob the database does not hold; a
    // reference with no fault names no blob.
    let over = with(&|r| r.size = 16_777_217);
    let refused = session.get_blob(getting_blob(&over)).unwrap_err();
    assert_status(
        &refused,
        Code::ResourceExhausted,
        limit,
        "the cap and one byte",
    );
    session.assert_serving("the cap and one byte");
    let not_found = Some("PERSIA_NOT_FOUND");
    for (what, reference) in [
        ("a reference to no blob", unknown()),
        ("32 annotations", with(&|r| r.user_meta = entries(32))),
    ] {
        let refused = session.get_blob(getting_blob(&reference)).unwrap_err();
        assert_status(&refused, Code::NotFound, not_found, what);
        session.assert_serving(what);
    }

    // A blob the database holds, asked for with another size or chunk size (§9.6): the caller's fault. Its own
    // reference reads it, whatever `mime` and annotations it carries: those are compared with nothing.
    let data = drawn_bytes(&mut Rng::new(seed(), 0x0B10_B4EF), 1000);
    let answer = session.put_blob(blob_of(data.clone())).unwrap();
    let held = stored_reference(answer, &data, "references");
    for (what, reference) in [
        ("a held blob with one byte more", {
            let mut longer = held.clone();
            longer.size += 1;
            longer
        }),
        ("a held blob with another chunk size", {
            let mut chunked = held.clone();
            chunked.chunk_size = 65_536;
            chunked
        }),
    ] {
        let refused = session.get_blob(getting_blob(&reference)).unwrap_err();
        assert_status(&refused, Code::InvalidArgument, INVALID, what);
        session.assert_serving(what);
    }
    let mut annotated = held.clone();
    annotated.mime = String::from("text/plain");
    annotated.user_meta = entries(32);
    for reference in [&held, &annotated] {
        let read = session.get_blob(getting_blob(reference)).unwrap();
        assert!(read == data, "the held blob through {reference:?}");
    }
    session.finish(&[]);
}

/// The answer to a `GetBlob` of `reference` on a database that does not hold its blob.
#[track_caller]
fn assert_not_stored(session: &mut Session, reference: &proto::BlobRef, what: &str) {
    match session.get_blob(getting_blob(reference)) {
        Ok(_) => panic!("{what}: the refused blob was stored"),
        Err(status) => assert_status(&status, Code::NotFound, Some("PERSIA_NOT_FOUND"), what),
    }
}

/// Hostile blobs (SPEC §12.2 `PutBlob`, "The blob cap", "Message sizes"), to the binary: an expected id that is no
/// id, or that the bytes do not have; a `mime` and annotations outside their rules; data of the cap and one byte;
/// and a message over the maximum message size. Each is refused with the code the SPEC names, and stores nothing:
/// the reference the embedded API gives the same bytes reads no blob, and after the two refusals of data too large
/// for a reference `GetBlob` would read, the database still has no pack file. After each the server answers
/// `Stats`. Then the same bytes with the id they do have are stored, the answer echoes the id it checked, and the
/// blob reads back.
#[test]
fn hostile_blobs_are_refused_with_the_specs_status_and_store_nothing() {
    let seed = seed();
    let mut session = Session::start("blobs");
    let mut rng = Rng::new(seed, 0x0B10_BBAD);
    let data = drawn_bytes(&mut rng, 5000);
    let other = drawn_bytes(&mut rng, 5000);
    let reference = reference_of(&data);
    let right = reference.blob_id.clone();
    let wrong = reference_of(&other).blob_id;
    let with = |change: &dyn Fn(&mut proto::PutBlobRequest)| {
        let mut request = blob_of(data.clone());
        change(&mut request);
        request
    };
    let expecting = |id: String| with(&|request| request.expected_blob_id = Some(id.clone()));

    let invalid = [
        // An expected id that is no id (the server's own refusal), the empty text too.
        ("an empty expected id", expecting(String::new())),
        (
            "an expected id that is a word",
            expecting("nope".to_owned()),
        ),
        (
            "the right id in upper case",
            expecting(right.to_uppercase()),
        ),
        ("the right id and one digit", expecting(format!("{right}0"))),
        (
            "the right id and a line break",
            expecting(format!("{right}\n")),
        ),
        ("the right id and a NUL", expecting(format!("{right}\0"))),
        ("an expected id of 1 MiB", expecting("a".repeat(1 << 20))),
        // An id that the bytes do not have: the embedded refusal.
        ("the id of other bytes", expecting(wrong)),
        ("the id of no bytes", expecting(EMPTY_ID.to_owned())),
        ("an id of zeros", expecting("0".repeat(64))),
        (
            "a key twice",
            with(&|r| r.user_meta = vec![entry("k", "1"), entry("k", "2")]),
        ),
        ("a mime of 256 bytes", with(&|r| r.mime = "m".repeat(256))),
        ("a mime with a NUL", with(&|r| r.mime = "a/b\0".to_owned())),
        ("a mime of 2 MiB", with(&|r| r.mime = "m".repeat(2 << 20))),
        (
            "an empty key",
            with(&|r| r.user_meta = vec![entry("", "v")]),
        ),
        (
            "a value of 1025 bytes",
            with(&|r| r.user_meta = vec![entry("k", &"v".repeat(1025))]),
        ),
    ];
    for (what, request) in invalid {
        let context = format!("seed {seed}: {what}");
        let refused = session.put_blob(request).unwrap_err();
        assert_status(&refused, Code::InvalidArgument, INVALID, &context);
        session.assert_serving(&context);
        assert_not_stored(&mut session, &reference, &context);
    }
    // More annotations than a blob may have, and a key of a megabyte twice: the server's own refusals.
    for (what, user_meta, message) in annotations_the_server_refuses() {
        let context = format!("seed {seed}: {what}");
        let request = with(&|r| r.user_meta.clone_from(&user_meta));
        let refused = session.put_blob(request).unwrap_err();
        assert_status(&refused, Code::InvalidArgument, INVALID, &context);
        assert_eq!(refused.message(), message, "{context}");
        session.assert_serving(&context);
        assert_not_stored(&mut session, &reference, &context);
    }
    // None of the refusals so far wrote anything: the database has no pack file yet, or an empty one. The two
    // refusals below are of bytes whose reference `GetBlob` cannot be asked for (a size over the cap is its own
    // refusal there), so what shows that they stored nothing is that the pack is still that.
    let pack = pack_of(&session.dir.path().join("app.persia"));
    let pack_len = || std::fs::metadata(&pack).map_or(0, |pack| pack.len());
    assert_eq!(pack_len(), 0, "seed {seed}: a refused blob wrote a pack");

    // Data of the cap and one byte, 16 777 217 bytes, in a message under the maximum message size: the service's
    // limit, whose message names the size and the cap. It comes before the request's other faults.
    let mut large = blob_of(vec![0x5a; 16_777_217]);
    for faults in [false, true] {
        if faults {
            large.expected_blob_id = Some("nope".to_owned());
            large.user_meta = vec![entry("k", "1"), entry("k", "2")];
        }
        let what = format!("the cap and one byte, other faults: {faults}");
        let refused = session.put_blob(large.clone()).unwrap_err();
        let limit = Some("PERSIA_LIMIT");
        assert_status(&refused, Code::ResourceExhausted, limit, &what);
        assert!(refused.message().contains("16777217"), "{refused}");
        assert!(refused.message().contains("16777216"), "{refused}");
        session.assert_serving(&what);
    }
    // A message of 17 825 793 bytes, one above the maximum: a `PutBlobRequest` with nothing but data is five bytes
    // longer than its data. The refusal of the message's size, which names the request limit and not the blob cap.
    let mut over = blob_of(large.data);
    over.data.resize(17_825_788, 0x5a);
    assert_eq!(persia_proto::encoded_len(&over), 17_825_793);
    let refused = session.put_blob(over).unwrap_err();
    assert_oversize(&refused, "17 MiB and one byte");
    assert!(!refused.message().contains("17825793"), "{refused}");
    session.assert_serving("17 MiB and one byte");
    // Nothing stored: neither the blob of the cap and one byte nor the data of the message over the maximum is in
    // the pack, which a blob of any length but none would have grown; and the 5000 bytes of the earlier refusals
    // are still no blob.
    let len = pack_len();
    assert_eq!(len, 0, "the large refusals wrote {len} bytes to the pack");
    assert_not_stored(&mut session, &reference, "after the refusals");

    // The same bytes with the id they have: stored, with the reference the embedded API gives them and the id the
    // server checked; and read back.
    let answer = session.put_blob(expecting(right.clone())).unwrap();
    assert_eq!(answer.expected_blob_id, Some(right));
    assert_eq!(answer.blob_ref.as_ref(), Some(&reference));
    let read = session.get_blob(getting_blob(&reference)).unwrap();
    assert!(read == data, "seed {seed}: not the bytes that were put");
    session.finish(&[]);
}
