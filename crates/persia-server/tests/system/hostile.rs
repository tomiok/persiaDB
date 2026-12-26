//! Hostile input over the wire (SPEC §12.2 "Errors", "Request ids"): the server answers each with the status the
//! SPEC names, a message of at most 1024 bytes and a request id, and goes on serving.

use std::io::{Read as _, Write as _};

use tonic::transport::Channel;

use super::support::{framed, message, raw};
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
/// count of what the stream put before it, the first message's one document, which stays put.
#[test]
fn put_messages_that_break_the_framing_end_the_stream_with_its_count() {
    let mut session = Session::start("framing");
    session.create(with_name("notes")).unwrap();
    for (id, what, broken, code) in [
        (
            "a",
            // One byte above the maximum message size, 17 825 792 (SPEC §12.2 "Message sizes"), written out.
            "a prefix that declares 17 825 793 bytes",
            framed(0, 17_825_793, ""),
            Code::OutOfRange,
        ),
        (
            "b",
            "fewer bytes than declared",
            framed(0, 100, "abc"),
            Code::Internal,
        ),
        (
            "c",
            "the compressed flag with no encoding",
            framed(1, 2, "\x0a\x00"),
            Code::Internal,
        ),
    ] {
        let whole = message(&put_by_hand("notes", &bare(id)));
        let status = session.call("Put", whole + &broken);
        assert_status(&status, code, None, what);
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
/// length. The refusals below name the length they found, which checks this number.
const AROUND_ONE_TEXT: usize = 12;

/// A message one byte above the maximum message size (SPEC §12.2 "Message sizes": 17 825 792 bytes, written out)
/// is refused by the transport from its declared length, for the `Put` stream as for the unary calls, with no
/// embedded code; the `Put` status carries its count, which is nothing. The same connection is served afterwards.
#[test]
fn oversize_documents_are_refused_and_the_server_goes_on() {
    let mut session = Session::start("oversize");
    session.create(with_name("notes")).unwrap();
    let seq = session.stats(&[]).unwrap().into_inner().manifest_seq;

    // No message here is read, so its text is no document and no id: only its length counts.
    let text = "x".repeat(17_825_793 - AROUND_ONE_TEXT);
    let deleting = session.delete("notes", &text).unwrap_err();
    let getting = session.get("notes", &text).unwrap_err();
    let putting = session.put(vec![putting("notes", vec![text])]).unwrap_err();
    for (call, status) in [("Put", &putting), ("Delete", &deleting), ("Get", &getting)] {
        assert_status(status, Code::OutOfRange, None, call);
        // The limit, and the length the message declared.
        assert!(status.message().contains("17825792"), "{call}: {status}");
        assert!(status.message().contains("17825793"), "{call}: {status}");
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
