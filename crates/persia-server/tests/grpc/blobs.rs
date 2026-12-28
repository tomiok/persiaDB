//! `PutBlob` and `GetBlob` over the channel (SPEC §12.2; ROADMAP 13.0.7): the embedded `put_blob` and
//! `get_blob_range` of the database, a blob whole in one message of at most 16 MiB of data.
//!
//! What the server must answer is taken from the embedded API: a reference from `put_blob` of the same bytes and
//! options on a database of its own ([`Twin`]: a blob's id, size and chunk size depend on its bytes and its options
//! alone), an embedded refusal from the same call there, and a blob's bytes from a read-only embedded open of the
//! *served* file ([`on_disk`]), which reads the pack the server writes. The checks the server makes itself (the
//! cap, the two ids' form, the count of the annotations, a repeated key, an absent reference) have their codes and
//! messages written out.
//!
//! The numbers are written out. A test that named the server's constant would follow a change of it.

use std::collections::BTreeMap;

use persia::BlobRef;
use tonic::Status;

use super::documents::{assert_refused, get};
use super::errors::{ERROR_CODE, is_generated, request_id, text};
use super::put::{batch, put};
use super::sizes::{assert_oversize, one_large_message};
use super::support::{Rng, key_offset, keys_as_written, parsed, seed};
use super::*;

/// The `mime` of a blob that was given none: the embedded default (SPEC §9.6).
const OCTET_STREAM: &str = "application/octet-stream";

/// The SHA-256 of no bytes: the id of the empty blob, and a well-formed id for a blob no test stores otherwise.
const EMPTY_ID: &str = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";

fn entry(key: &str, value: &str) -> proto::MetaEntry {
    proto::MetaEntry {
        key: key.to_owned(),
        value: value.to_owned(),
    }
}

/// A `PutBlobRequest` of `data` with nothing else set.
fn of(data: &[u8]) -> proto::PutBlobRequest {
    proto::PutBlobRequest {
        data: data.to_vec(),
        ..proto::PutBlobRequest::default()
    }
}

fn put_blob(
    served: &Served,
    client: &mut Client,
    request: proto::PutBlobRequest,
) -> Result<proto::PutBlobResponse, Status> {
    served
        .runtime
        .block_on(client.put_blob(request))
        .map(tonic::Response::into_inner)
}

/// `PutBlob` of a request the server takes: the reference it answers.
#[track_caller]
fn stored(served: &Served, client: &mut Client, request: proto::PutBlobRequest) -> proto::BlobRef {
    put_blob(served, client, request).unwrap().blob_ref.unwrap()
}

/// `GetBlob` of `blob_ref`, from a commit at least `min_seq`.
fn get_blob(
    served: &Served,
    client: &mut Client,
    blob_ref: Option<&proto::BlobRef>,
    min_seq: u64,
) -> Result<proto::GetBlobResponse, Status> {
    let request = proto::GetBlobRequest {
        blob_ref: blob_ref.cloned(),
        min_seq,
    };
    served
        .runtime
        .block_on(client.get_blob(request))
        .map(tonic::Response::into_inner)
}

/// `len` bytes drawn from the run's seed: no two streams give the same blob, and no chunk repeats another.
fn bytes(len: usize, stream: u64) -> Vec<u8> {
    let mut rng = Rng::new(seed(), stream);
    let mut drawn = Vec::with_capacity(len + 8);
    while drawn.len() < len {
        drawn.extend(rng.next().to_le_bytes());
    }
    drawn.truncate(len);
    drawn
}

/// An embedded reference as the protocol writes it, by the tests' own hand: the id's text, and the annotations in
/// the byte order of their keys.
fn as_proto(reference: &BlobRef) -> proto::BlobRef {
    proto::BlobRef {
        blob_id: reference.blob_id().to_string(),
        size: reference.size(),
        mime: reference.mime().to_owned(),
        chunk_size: reference.chunk_size(),
        user_meta: reference
            .user_meta()
            .iter()
            .map(|(key, value)| entry(key, value))
            .collect(),
    }
}

/// The embedded reference a well-formed reference of the protocol writes.
#[track_caller]
fn as_embedded(reference: &proto::BlobRef) -> BlobRef {
    let user_meta: BTreeMap<String, String> = reference
        .user_meta
        .iter()
        .map(|entry| (entry.key.clone(), entry.value.clone()))
        .collect();
    assert_eq!(user_meta.len(), reference.user_meta.len(), "a key twice");
    persia::blob_ref(
        reference.blob_id.parse().unwrap(),
        reference.size,
        reference.mime.clone(),
        reference.chunk_size,
        user_meta,
    )
    .unwrap()
}

/// The options the embedded `put_blob` gets for `request`, as SPEC §12.2 says the server builds them: no `mime`
/// option for an empty `mime`, every annotation, and the expected id when the request has one. For a request with
/// no fault of its own (the server refuses more than 32 annotations, a repeated key and an id that is not one before
/// the embedded call).
#[track_caller]
fn options(request: &proto::PutBlobRequest) -> PutBlobOptions {
    let mut options = PutBlobOptions::new();
    if !request.mime.is_empty() {
        options = options.mime(request.mime.clone());
    }
    for entry in &request.user_meta {
        options = options.user_meta(entry.key.clone(), entry.value.clone());
    }
    if let Some(expected) = &request.expected_blob_id {
        options = options.expected_id(expected.parse().unwrap());
    }
    options
}

/// An embedded database of its own: what the embedded API answers to the call a `PutBlob` makes.
struct Twin {
    db: Db,
    _dir: tempfile::TempDir,
}

impl Twin {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(dir.path().join("app.persia")).unwrap();
        Self { db, _dir: dir }
    }

    /// The embedded `put_blob` of `request`'s bytes with [`options`].
    fn put(&self, request: &proto::PutBlobRequest) -> persia::Result<BlobRef> {
        self.db.put_blob(&request.data[..], &options(request))
    }

    /// The reference the embedded API gives `data` with the default options.
    #[track_caller]
    fn reference(&self, data: &[u8]) -> BlobRef {
        self.put(&of(data)).unwrap()
    }
}

/// A status the service made itself for a request no embedded call saw: the gRPC code, the embedded code's name,
/// the message written out, and a request id.
#[track_caller]
fn assert_made(refused: &Status, code: Code, name: &str, message: &str, what: &str) {
    assert_eq!(refused.code(), code, "{what}: {refused}");
    assert_eq!(
        text(refused.metadata(), ERROR_CODE),
        Some(name),
        "{what}: {refused:?}"
    );
    assert_eq!(refused.message(), message, "{what}");
    assert!(
        is_generated(&request_id(refused.metadata())),
        "{what}: {refused:?}"
    );
}

/// The length of the served database's pack file, `<db>.blobs` (SPEC §9.3); 0 while it does not exist.
fn pack_len(path: &Path) -> u64 {
    let mut pack = path.as_os_str().to_owned();
    pack.push(".blobs");
    std::fs::metadata(pack).map_or(0, |pack| pack.len())
}

/// Whether the database at `path` holds the blob `reference` names, by an embedded read of its first byte range
/// (an empty range for an empty blob): the embedded `NotFound` is the one answer that says it does not.
#[track_caller]
fn holds(db: &Db, reference: &BlobRef) -> bool {
    match db.get_blob_range(reference, 0..reference.size().min(1)) {
        Ok(_) => true,
        Err(err) => {
            assert_eq!(err.code(), ErrorCode::NotFound, "{err}");
            false
        }
    }
}

/// ROADMAP 13.0.7's own [T], the round trips: a blob of no byte, of one byte and of the cap, 16 777 216 bytes,
/// goes in through `PutBlob` and comes back through `GetBlob` byte for byte. The reference is the one the embedded
/// API gives those bytes, and the blob is in the served file before any `Commit`. A blob of the cap is over a tonic
/// client's default receive limit: the client that reads it raised its own.
#[test]
fn blobs_of_no_byte_one_byte_and_the_cap_round_trip() {
    let _one = one_large_message();
    let served = Served::start(OpenOptions::new());
    let mut client = served.client();
    let mut raised = served.client().max_decoding_message_size(usize::MAX);
    let seq = served.stats(&mut client).manifest_seq;
    let twin = Twin::new();

    for (len, stream) in [(0, 1), (1, 2), (16_777_216, 3)] {
        let data = bytes(len, stream);
        let answer = put_blob(&served, &mut client, of(&data)).unwrap();
        let reference = answer.blob_ref.unwrap();
        assert_eq!(reference.size, u64::try_from(len).unwrap(), "{len}");
        assert_eq!(reference.mime, OCTET_STREAM, "{len}");
        assert_eq!(reference.user_meta, [], "{len}");
        assert_eq!(reference, as_proto(&twin.reference(&data)), "{len}");
        assert_eq!(answer.expected_blob_id, None, "{len}: no id was sent");
        assert_eq!(answer.manifest_seq, seq, "{len}: a blob moves no seq");

        let read = get_blob(&served, &mut raised, Some(&reference), seq).unwrap();
        // Not `assert_eq!`: a failure would print both blobs.
        assert!(read.data == data, "{len}: not the bytes that were put");
        assert_eq!(read.manifest_seq, seq, "{len}");
        // The served file holds it, with no `Commit` and before any stop.
        let on_disk = on_disk(&served.path)
            .get_blob_range(&as_embedded(&reference), 0..reference.size)
            .unwrap();
        assert!(on_disk == data, "{len}: not the bytes on disk");

        // A default client reads the small ones, and refuses the blob of the cap itself: the refusal names its
        // own limit of 4 MiB, which is no limit of the server's.
        let default = get_blob(&served, &mut client, Some(&reference), 0);
        if len > 4 << 20 {
            let refused = default.unwrap_err();
            assert_eq!(refused.code(), Code::OutOfRange, "{refused}");
            assert!(refused.message().contains("4194304"), "{refused}");
            assert_eq!(text(refused.metadata(), ERROR_CODE), None, "{refused:?}");
        } else {
            assert!(default.unwrap().data == data, "{len}");
        }
    }
    // The empty blob's id is the SHA-256 of no bytes: the ids are the embedded API's, not the server's.
    let empty = stored(&served, &mut client, of(&[]));
    assert_eq!(empty.blob_id, EMPTY_ID);

    drop((client, raised));
    served.stop();
}

/// The bytes of a protobuf varint of `value`: seven bits a byte.
fn varint_len(mut value: u64) -> usize {
    let mut bytes = 1;
    while value >= 0x80 {
        value >>= 7;
        bytes += 1;
    }
    bytes
}

/// The longest `GetBlobResponse` is 16 777 232 bytes (SPEC §12.2 "Message sizes"): data of the cap, the 5 bytes of
/// its tag and length, and the 11 of the largest `manifest_seq`. A client whose receive limit is exactly that
/// number reads a blob of the cap. The response the server sends here is shorter by what its `manifest_seq` saves
/// (a seq of two bytes, after 128 commits, where the largest takes ten), and the test checks its arithmetic on that
/// response from both sides: a client whose limit is the response's length reads it, and a client whose limit is
/// one byte less refuses it, in the client, by its own limit. That data of the cap with a `manifest_seq` of
/// 2^64 − 1 encodes to 16 777 232 bytes is `persia-proto`'s test, which has the encoder.
///
/// The seq itself is not compared: 128 creates leave enough dead space for a container compaction of the server's
/// own, which commits and raises it (seen: a seq of 128 and a file of 1 630 928 bytes when the creates ended, 129
/// and 62 768 bytes at the first answer). The response's length depends on the seq's length alone, two bytes from
/// 128 to 16 383, which each answer is held to.
#[test]
fn a_receive_limit_of_the_longest_get_blob_response_reads_a_blob_of_the_cap() {
    const LONGEST: usize = 16_777_232;
    let _one = one_large_message();
    let served = Served::start(OpenOptions::new());
    let mut client = served.client();
    // A seq that takes two bytes as a varint: each create is a commit.
    let mut seq = served.stats(&mut client).manifest_seq;
    while seq < 128 {
        let request = proto::CreateCollectionRequest {
            schema_json: format!(r#"{{"name": "c{seq}", "fields": {{}}}}"#),
        };
        let created = served.runtime.block_on(client.create_collection(request));
        let after = created.unwrap().into_inner().manifest_seq;
        assert!(after > seq, "a create that committed nothing");
        seq = after;
    }
    assert_eq!(varint_len(seq), 2, "{seq}");
    let data = bytes(16_777_216, 20);
    let reference = stored(&served, &mut client, of(&data));

    // The response as protobuf encodes it: a tag, a four-byte length and the data, then a tag and the seq.
    let encoded = 1 + 4 + data.len() + 1 + varint_len(seq);
    assert_eq!(encoded, 16_777_224);
    assert!(encoded <= LONGEST);
    assert_eq!(LONGEST, 1 + 4 + data.len() + 1 + varint_len(u64::MAX));
    for (what, limit) in [("the longest response", LONGEST), ("this one", encoded)] {
        let mut exact = served.client().max_decoding_message_size(limit);
        let read = get_blob(&served, &mut exact, Some(&reference), seq).unwrap();
        assert!(read.data == data, "{what}: not the bytes that were put");
        let answered = read.manifest_seq;
        assert!(answered >= seq, "{what}: {answered}");
        assert_eq!(varint_len(answered), 2, "{what}: {answered}");
    }
    // One byte less: the client refuses the response by its own limit, which is no limit of the server's.
    let mut short = served.client().max_decoding_message_size(encoded - 1);
    let refused = get_blob(&served, &mut short, Some(&reference), seq).unwrap_err();
    assert_eq!(refused.code(), Code::OutOfRange, "{refused}");
    assert!(refused.message().contains("16777223"), "{refused}");
    assert!(refused.message().contains("16777224"), "{refused}");
    assert_eq!(text(refused.metadata(), ERROR_CODE), None, "{refused:?}");

    drop((client, short));
    served.stop();
}

/// ROADMAP 13.0.7's own [T], the two refusals of a blob that is too large (SPEC §12.2 "Message sizes"). Data of the
/// cap and one byte, in a message under the maximum message size, is the service's `RESOURCE_EXHAUSTED` with
/// `PERSIA_LIMIT`, whose message names the size and the cap; so is the data of the longest message the server reads,
/// 17 825 792 bytes. One byte of message more and the message is refused for its size before the handler runs, with
/// the same code and the request limit's message (ROADMAP 13.0.12). Neither stores anything.
#[test]
fn data_over_the_cap_is_a_limit_and_so_is_a_message_over_the_maximum() {
    let _one = one_large_message();
    let served = Served::start(OpenOptions::new());
    let mut client = served.client();
    let seq = served.stats(&mut client).manifest_seq;
    let twin = Twin::new();
    assert_eq!(pack_len(&served.path), 0, "no blob yet: no pack");

    // The cap and one byte.
    let mut data = bytes(16_777_217, 4);
    let over = twin.reference(&data);
    let refused = put_blob(&served, &mut client, of(&data)).unwrap_err();
    assert_made(
        &refused,
        Code::ResourceExhausted,
        "PERSIA_LIMIT",
        "blob data of 16777217 bytes: a PutBlob message carries at most 16777216",
        "the cap and one byte",
    );

    // A `PutBlobRequest` with nothing but data is five bytes longer than its data (a tag and a four-byte length),
    // so data of 17 825 787 bytes is a message of exactly 17 825 792: it reaches the service, which names the
    // data's size, and that checks the five.
    data.resize(17_825_787, 7);
    let longest = twin.reference(&data);
    let refused = put_blob(&served, &mut client, of(&data)).unwrap_err();
    assert_made(
        &refused,
        Code::ResourceExhausted,
        "PERSIA_LIMIT",
        "blob data of 17825787 bytes: a PutBlob message carries at most 16777216",
        "the longest message",
    );

    // One byte more, a message of 17 825 793: the refusal of the message's size, which names the request limit
    // and its flag, not the declared length and not the blob cap.
    data.push(7);
    let request = of(&data);
    drop(data);
    assert_eq!(persia_proto::encoded_len(&request), 17_825_793);
    let refused = put_blob(&served, &mut client, request).unwrap_err();
    assert_oversize(&refused, 17_825_792, "a message of 17 825 793 bytes");
    assert!(is_generated(&request_id(refused.metadata())), "{refused:?}");
    assert!(!refused.message().contains("17825793"), "{refused}");

    // Nothing was stored: the server made no pack, moved no seq and goes on; after its stop the file holds
    // neither blob.
    assert_eq!(pack_len(&served.path), 0, "a refused blob wrote a pack");
    assert_eq!(served.stats(&mut client).manifest_seq, seq);
    drop(client);
    let (path, _notes, _dir) = served.stop();
    let db = Db::open(&path).unwrap();
    assert!(!holds(&db, &over), "the blob of the cap and one byte");
    assert!(!holds(&db, &longest), "the blob of the longest message");
    db.close().unwrap();
}

/// A document's reference read back through `GetBlob` (SPEC §12.2, §6.4.1): `PutBlob` stores the bytes, a `Put`
/// puts a document whose `blob` object holds the reference, into a collection made by `CreateCollection`, `Get`
/// returns the document, and the reference taken from its JSON reads the blob, byte for byte.
#[test]
fn a_documents_blob_reference_reads_back_through_get_blob() {
    let served = Served::start(OpenOptions::new());
    let mut client = served.client();
    let schema_json = r#"{"name": "files", "fields": {"title": {"type": "text", "stored": true}}}"#;
    let request = proto::CreateCollectionRequest {
        schema_json: schema_json.to_owned(),
    };
    served
        .runtime
        .block_on(client.create_collection(request))
        .unwrap();

    let data = bytes(100_000, 5);
    let mut request = of(&data);
    request.mime = "image/png".to_owned();
    request.user_meta = vec![entry("filename", "cat.png"), entry("camera", "x100")];
    let reference = stored(&served, &mut client, request);

    // The `blob` object of SPEC §6.4.1, written from the reference `PutBlob` returned, its keys in no special order.
    let document = format!(
        concat!(
            r#"{{"id": "cat", "title": "a cat", "blob": {{"size": {size}, "blob_id": "{id}", "#,
            r#""mime": "{mime}", "user_meta": {{"filename": "cat.png", "camera": "x100"}}, "#,
            r#""chunk_size": {chunk_size}}}}}"#
        ),
        size = reference.size,
        id = reference.blob_id,
        mime = reference.mime,
        chunk_size = reference.chunk_size,
    );
    put(&served, &mut client, vec![batch("files", &[&document])]).unwrap();

    let got = get(&served, &mut client, "files", "cat", 0).unwrap();
    let document_json = got.document_json.unwrap();
    let read = parsed(&document_json);
    // Every order of keys below is the text's: `serde_json` sorts the keys of the value it reads, so the keys of
    // an object are put in the order of their byte offsets in the text the server sent. The first object after the
    // document's `"blob"` is the blob, and the first after the blob's `"user_meta"` is the annotations.
    assert_eq!(
        keys_as_written(&document_json, &read),
        ["id", "blob", "title"]
    );
    let blob = &read["blob"];
    let blob_text = document_json
        .get(key_offset(&document_json, "blob")..)
        .unwrap();
    assert_eq!(
        keys_as_written(blob_text, blob),
        ["blob_id", "chunk_size", "mime", "size", "user_meta"],
        "the keys of SPEC §6.4.1's output, in byte order"
    );
    let meta = &blob["user_meta"];
    let meta_text = blob_text.get(key_offset(blob_text, "user_meta")..).unwrap();
    let from_document = proto::BlobRef {
        blob_id: blob["blob_id"].as_str().unwrap().to_owned(),
        size: blob["size"].as_u64().unwrap(),
        mime: blob["mime"].as_str().unwrap().to_owned(),
        chunk_size: u32::try_from(blob["chunk_size"].as_u64().unwrap()).unwrap(),
        user_meta: keys_as_written(meta_text, meta)
            .into_iter()
            .map(|key| entry(key, meta[key].as_str().unwrap()))
            .collect(),
    };
    assert_eq!(from_document, reference, "the reference PutBlob returned");

    let read = get_blob(&served, &mut client, Some(&from_document), 0).unwrap();
    assert!(read.data == data, "not the bytes that were put");

    // A document that names a blob the database does not hold is refused, and puts nothing (SPEC §9.6): the
    // reference of a document is checked as `GetBlob` checks one.
    let dangling = document
        .replace(&reference.blob_id, EMPTY_ID)
        .replace("\"cat\"", "\"dangling\"");
    let refused = put(&served, &mut client, vec![batch("files", &[&dangling])]).unwrap_err();
    assert_eq!(refused.code(), Code::NotFound, "{refused}");
    assert_eq!(
        text(refused.metadata(), ERROR_CODE),
        Some("PERSIA_NOT_FOUND")
    );
    let absent = get(&served, &mut client, "files", "dangling", 0).unwrap();
    assert_eq!(absent.document_json, None);

    drop(client);
    served.stop();
}

/// The same bytes put twice are one blob (SPEC §12.2, §9.2): the two references have one id, one size and one
/// chunk size, each carries its own call's `mime` and `user_meta`, and both read the blob back.
///
/// On disk the second put is not free, and the test asserts what was measured, for a blob of 200 000 bytes, for
/// one of 1 000 and for the empty one: a put of bytes the database holds writes them to the pack again before it
/// finds the blob bound, whatever the blob's size, so the pack grows by the blob's length again; only the empty
/// blob, which has no bytes, adds nothing. The server's stop keeps those bytes, and the next read-write open of the
/// file cuts them off. The numbers are at the assertions.
#[test]
fn the_same_bytes_put_twice_are_one_blob() {
    for (size, stream) in [(200_000, 6), (1_000, 18), (0, 19)] {
        let served = Served::start(OpenOptions::new());
        let mut client = served.client();
        let seq = served.stats(&mut client).manifest_seq;
        let data = bytes(size, stream);
        let len = u64::try_from(data.len()).unwrap();

        let empty = pack_len(&served.path);
        let mut first = of(&data);
        first.mime = "text/plain".to_owned();
        first.user_meta = vec![entry("name", "first")];
        let first = put_blob(&served, &mut client, first).unwrap();
        let once = pack_len(&served.path);

        let mut second = of(&data);
        second.mime = "image/png".to_owned();
        second.user_meta = vec![entry("other", "second"), entry("name", "again")];
        let second = put_blob(&served, &mut client, second).unwrap();
        let twice = pack_len(&served.path);

        let (first, second) = (first.blob_ref.unwrap(), second.blob_ref.unwrap());
        assert_eq!(
            (&second.blob_id, second.size, second.chunk_size),
            (&first.blob_id, first.size, first.chunk_size),
            "{len}: one blob"
        );
        assert_eq!(first.size, len);
        assert_eq!(
            (first.mime.as_str(), second.mime.as_str()),
            ("text/plain", "image/png"),
            "{len}"
        );
        assert_eq!(first.user_meta, [entry("name", "first")], "{len}");
        assert_eq!(
            second.user_meta,
            [entry("name", "again"), entry("other", "second")],
            "{len}: the second call's own annotations, in key byte order"
        );
        for reference in [&first, &second] {
            let read = get_blob(&served, &mut client, Some(reference), 0).unwrap();
            assert!(read.data == data, "{len}: not the bytes that were put");
            assert_eq!(read.manifest_seq, seq, "{len}");
        }
        // A third put with no options at all: the same blob again, with the default `mime`.
        let third = stored(&served, &mut client, of(&data));
        assert_eq!(
            (&third.blob_id, third.mime.as_str()),
            (&first.blob_id, OCTET_STREAM),
            "{len}"
        );
        let thrice = pack_len(&served.path);

        drop(client);
        let (path, _notes, _dir) = served.stop();
        let stopped = pack_len(&path);
        // A read-write open and its close: the next writer of the file.
        Db::open(&path).unwrap().close().unwrap();
        let reopened = pack_len(&path);
        println!(
            "pack lengths for a blob of {len} bytes: empty {empty}, put once {once}, twice {twice}, thrice \
             {thrice}, after the stop {stopped}, after a reopen {reopened}"
        );
        // Measured on 2026-12-26 (Linux). No pack before the first blob, whatever its size. A blob of 200 000
        // bytes: 212 480 bytes after the first put; 412 544 after the second and 612 608 after the third, 200 064
        // more each; 612 608 still after the server's stop; 212 480 after the next read-write open. A blob of
        // 1 000 bytes: 13 480, then 14 544 and 15 608, 1 064 more each; 15 608 after the stop; 13 480 after the
        // open. The empty blob: 12 408 at every point. So each put of bytes the database holds appends them to
        // the pack again (the blob's length and a frame's 64 bytes), under the 64 KiB a blob is bound in one step
        // up to as over it: the embedded `put_blob` stages a blob's bytes before it asks whether the blob is
        // bound. The server's own close keeps them, and the next writer's open cuts the pack back to what the
        // first put left (SPEC §9.2, §9.3). The relations are asserted, not the frames' sizes.
        assert_eq!(empty, 0, "{len}: a database with no blob has no pack");
        assert!(once > len, "{len}: the first put: {once}");
        let again = twice - once;
        if len == 0 {
            assert_eq!(again, 0, "the empty blob has no bytes to write again");
        } else {
            assert!(again >= len, "{len}: the second put appended {again} bytes");
        }
        assert_eq!(
            thrice - twice,
            again,
            "{len}: the third put appended as the second"
        );
        assert_eq!(stopped, thrice, "{len}: the server's close cut the pack");
        assert_eq!(
            reopened, once,
            "{len}: the next writer's open leaves one copy"
        );

        let db = Db::open(&path).unwrap();
        for reference in [&first, &second, &third] {
            let read = db.get_blob_range(&as_embedded(reference), 0..len).unwrap();
            assert!(read == data, "{len}: after the reopen");
        }
        db.close().unwrap();
    }
}

/// The other half of what a second put of the same bytes costs on disk (SPEC §9.2: "unless a later bind was
/// committed after them"): when another blob is stored after the duplicate, the duplicate's bytes lie before the
/// new blob in the pack, and the next read-write open cannot cut them off. Measured, and asserted as measured: see
/// the numbers at the assertions.
#[test]
fn a_duplicate_followed_by_another_blob_stays_in_the_pack_after_a_reopen() {
    let served = Served::start(OpenOptions::new());
    let mut client = served.client();
    let data = bytes(200_000, 16);
    let other = bytes(100_000, 17);
    let len = u64::try_from(data.len()).unwrap();

    let first = stored(&served, &mut client, of(&data));
    let once = pack_len(&served.path);
    let again = stored(&served, &mut client, of(&data));
    assert_eq!(again, first);
    let twice = pack_len(&served.path);
    let later = stored(&served, &mut client, of(&other));
    let with_other = pack_len(&served.path);

    drop(client);
    let (path, _notes, _dir) = served.stop();
    let stopped = pack_len(&path);
    Db::open(&path).unwrap().close().unwrap();
    let reopened = pack_len(&path);
    println!(
        "pack lengths for a blob of {len} bytes, put twice, then another of {}: put once {once}, twice {twice}, \
         with the other {with_other}, after the stop {stopped}, after a reopen {reopened}",
        other.len()
    );
    // Measured on 2026-12-26 (Linux): 212 480 bytes after the first put, 412 544 after the second, 512 736 with
    // the other blob, and 512 736 still after the stop and after the next read-write open. The duplicate's
    // 200 064 bytes stay in the pack until a pack rewrite (`persia gc`, SPEC §9.5): the open cuts only what lies
    // after the last blob that was bound.
    let duplicate = twice - once;
    assert!(
        duplicate >= len,
        "the second put appended {duplicate} bytes"
    );
    assert!(with_other > twice, "the other blob: {with_other}");
    assert_eq!(stopped, with_other, "the server's close changed the pack");
    assert_eq!(
        reopened, with_other,
        "the next writer's open cut bytes that lie before a bound blob"
    );

    let db = Db::open(&path).unwrap();
    assert!(db.get_blob_range(&as_embedded(&first), 0..len).unwrap() == data);
    let read = db.get_blob_range(&as_embedded(&later), 0..later.size);
    assert!(read.unwrap() == other, "the other blob");
    db.close().unwrap();
}

/// `expected_blob_id` (SPEC §12.2, §9.6): the id the bytes have is accepted and echoed, also for bytes the database
/// already holds; a request that sent none gets no echo; an id the bytes do not have is the embedded
/// `INVALID_ARGUMENT`, with its message, and stores nothing; a text that is not 64 lowercase hex digits is the
/// service's own `INVALID_ARGUMENT`, the empty text too.
#[test]
#[allow(clippy::too_many_lines)] // one call for each answer of the expected id, with its echo and what is stored
fn an_expected_blob_id_is_checked_and_echoed() {
    let served = Served::start(OpenOptions::new());
    let mut client = served.client();
    let twin = Twin::new();
    let data = bytes(70_000, 7);
    let other = bytes(70_000, 8);
    let right = twin.reference(&data).blob_id().to_string();
    let wrong = twin.reference(&other).blob_id().to_string();
    assert_ne!(right, wrong);
    let expecting = |data: &[u8], id: &str| proto::PutBlobRequest {
        expected_blob_id: Some(id.to_owned()),
        ..of(data)
    };

    // An id the bytes do not have, first, while the database holds neither blob: the embedded refusal, and the
    // blob the put would have made is not there.
    let same = twin.put(&expecting(&data, &wrong)).unwrap_err();
    assert_eq!(same.code(), ErrorCode::InvalidArgument, "{same}");
    assert!(
        same.message().contains(&right) && same.message().contains(&wrong),
        "{same}"
    );
    let refused = put_blob(&served, &mut client, expecting(&data, &wrong)).unwrap_err();
    assert_refused(
        &refused,
        Code::InvalidArgument,
        "PERSIA_INVALID_ARGUMENT",
        &same,
        "an id the bytes do not have",
    );
    let would_be = as_proto(&twin.reference(&data));
    let missing = get_blob(&served, &mut client, Some(&would_be), 0).unwrap_err();
    assert_eq!(missing.code(), Code::NotFound, "{missing}");
    assert_eq!(
        text(missing.metadata(), ERROR_CODE),
        Some("PERSIA_NOT_FOUND"),
        "nothing was stored"
    );
    assert_eq!(pack_len(&served.path), 0, "the refused blob wrote a pack");

    // The id the bytes have: accepted, and echoed as it was sent.
    let answer = put_blob(&served, &mut client, expecting(&data, &right)).unwrap();
    assert_eq!(answer.expected_blob_id.as_deref(), Some(right.as_str()));
    let reference = answer.blob_ref.unwrap();
    assert_eq!(reference, would_be);
    assert_eq!(reference.blob_id, right);
    // No id sent, no echo: the field is absent, never an empty text.
    let answer = put_blob(&served, &mut client, of(&data)).unwrap();
    assert_eq!(answer.expected_blob_id, None);
    assert_eq!(answer.blob_ref.unwrap(), would_be);
    // Bytes the database holds, with the right id and with a wrong one: checked all the same.
    let answer = put_blob(&served, &mut client, expecting(&data, &right)).unwrap();
    assert_eq!(answer.expected_blob_id.as_deref(), Some(right.as_str()));
    let refused = put_blob(&served, &mut client, expecting(&data, &wrong)).unwrap_err();
    assert_eq!(refused.code(), Code::InvalidArgument, "{refused}");
    assert_eq!(refused.message(), same.message());
    // The empty blob, by the id every client can know.
    let answer = put_blob(&served, &mut client, expecting(&[], EMPTY_ID)).unwrap();
    assert_eq!(answer.expected_blob_id.as_deref(), Some(EMPTY_ID));
    assert_eq!(answer.blob_ref.unwrap().blob_id, EMPTY_ID);

    // A text that is not an id: the service's own refusal, which names the field.
    let upper = right.to_uppercase();
    let not_hex = format!("{}g", right.get(..63).unwrap());
    let padded = format!("{right} ");
    for (what, id, message) in [
        (
            "the empty text",
            "",
            "blob id must be 64 hex characters, got 0 bytes",
        ),
        (
            "63 digits",
            right.get(..63).unwrap(),
            "blob id must be 64 hex characters, got 63 bytes",
        ),
        (
            "65 digits",
            &format!("{right}0"),
            "blob id must be 64 hex characters, got 65 bytes",
        ),
        (
            "a space after the id",
            &padded,
            "blob id must be 64 hex characters, got 65 bytes",
        ),
        (
            "a character that is not a hex digit",
            &not_hex,
            "blob id has a byte that is not a lowercase hex digit at index 63",
        ),
    ] {
        let refused = put_blob(&served, &mut client, expecting(&other, id)).unwrap_err();
        assert_made(
            &refused,
            Code::InvalidArgument,
            "PERSIA_INVALID_ARGUMENT",
            &format!("invalid expected_blob_id: {message}"),
            what,
        );
    }
    // Upper case hex is not the id's text form (SPEC §9.1): refused at its first letter, whichever digit that is.
    let refused = put_blob(&served, &mut client, expecting(&other, &upper)).unwrap_err();
    assert_eq!(refused.code(), Code::InvalidArgument, "{refused}");
    assert!(
        refused.message().starts_with(
            "invalid expected_blob_id: blob id has a byte that is not a lowercase hex digit"
        ),
        "{refused}"
    );
    // None of them stored its bytes.
    let other = as_proto(&twin.reference(&other));
    let missing = get_blob(&served, &mut client, Some(&other), 0).unwrap_err();
    assert_eq!(missing.code(), Code::NotFound, "{missing}");

    drop(client);
    served.stop();
}

/// The details of a `PutBlob` (SPEC §12.2, §9.1): an empty `mime` is the embedded default, a `mime` and
/// annotations are in the reference returned, more than 32 annotations and a key given twice are the service's own
/// `INVALID_ARGUMENT`, and the store's limits are the embedded refusals, with their codes and messages. No `PutBlob`
/// moves `manifest_seq`, answered or refused.
#[test]
#[allow(clippy::too_many_lines)] // one call for each rule of a `PutBlob`'s `mime` and annotations
fn put_blob_stores_its_mime_and_annotations_and_refuses_as_the_embedded_api() {
    let served = Served::start(OpenOptions::new());
    let mut client = served.client();
    let seq = served.stats(&mut client).manifest_seq;
    let twin = Twin::new();
    let data = bytes(1000, 9);
    let with = |mime: &str, user_meta: Vec<proto::MetaEntry>| proto::PutBlobRequest {
        mime: mime.to_owned(),
        user_meta,
        ..of(&data)
    };

    // An empty `mime`: the default the embedded API gives a blob with no `mime` option.
    let plain = put_blob(&served, &mut client, with("", vec![])).unwrap();
    assert_eq!(plain.manifest_seq, seq);
    let plain = plain.blob_ref.unwrap();
    assert_eq!(plain.mime, OCTET_STREAM);
    assert_eq!(
        plain,
        as_proto(&twin.db.put_blob(&data[..], &PutBlobOptions::new()).unwrap())
    );

    // A `mime` and annotations: stored in the reference, the annotations in key byte order; the longest of each
    // the store takes (SPEC §9.1): a `mime` of 255 bytes, 32 entries, a key of 128 bytes, a value of 1024.
    let longest_mime = "m".repeat(255);
    let full: Vec<proto::MetaEntry> = (0..32)
        .rev()
        .map(|n| entry(&format!("{n:0>128}"), &"v".repeat(1024)))
        .collect();
    for request in [
        with(
            "image/png",
            vec![entry("b", "2"), entry("a", "1"), entry("empty", "")],
        ),
        with(&longest_mime, full.clone()),
    ] {
        let answer = put_blob(&served, &mut client, request.clone()).unwrap();
        assert_eq!(answer.manifest_seq, seq);
        let reference = answer.blob_ref.unwrap();
        assert_eq!(reference.mime, request.mime);
        let mut sorted = request.user_meta.clone();
        sorted.sort_by(|a, b| a.key.cmp(&b.key));
        assert_eq!(reference.user_meta, sorted);
        assert_eq!(reference, as_proto(&twin.put(&request).unwrap()));
        // The reference reads the blob, annotations and all.
        let read = get_blob(&served, &mut client, Some(&reference), 0).unwrap();
        assert_eq!(read.data, data);
    }

    // A key given twice, with equal values or not: the service's own refusal. The embedded builder would keep the
    // last value and store the blob.
    for second in ["1", "2"] {
        let request = with(
            "",
            vec![entry("k", "1"), entry("z", "9"), entry("k", second)],
        );
        let refused = put_blob(&served, &mut client, request).unwrap_err();
        assert_made(
            &refused,
            Code::InvalidArgument,
            "PERSIA_INVALID_ARGUMENT",
            r#"user_meta has the key "k" twice"#,
            "a key twice",
        );
    }
    // A key of 129 bytes twice, one byte over the longest a key may be: named by its length, not sent back.
    let long = "k".repeat(129);
    let request = with("", vec![entry(&long, "1"), entry(&long, "2")]);
    let refused = put_blob(&served, &mut client, request).unwrap_err();
    assert_made(
        &refused,
        Code::InvalidArgument,
        "PERSIA_INVALID_ARGUMENT",
        "user_meta has a key of 129 bytes twice",
        "a key of 129 bytes twice",
    );

    // 33 annotations, one more than a blob may have: the service's own refusal, by the count, in the format
    // layer's words for the fault and without the embedded context in front of them. The count comes before the
    // repeated key, and it is the entries that are counted, not their keys: 33 entries under 32 keys, which the
    // embedded options would hold as 32 annotations and store, and 33 entries under one key, are refused alike.
    let mut one_more = full;
    one_more.push(entry("one-more", ""));
    let same = twin.put(&with("", one_more.clone())).unwrap_err();
    assert_eq!(same.code(), ErrorCode::InvalidArgument, "{same}");
    assert!(
        same.message()
            .ends_with(": 33 user_meta entries, at most 32 allowed"),
        "the embedded refusal ends with the words the server's is: {same}"
    );
    let mut shared = one_more.clone();
    shared.truncate(32);
    shared.push(entry(&shared.first().unwrap().key.clone(), "again"));
    assert!(twin.put(&with("", shared.clone())).is_ok(), "32 keys");
    for (what, user_meta) in [
        ("33 annotations", one_more),
        ("33 annotations under 32 keys", shared),
        ("one key 33 times", vec![entry("k", "v"); 33]),
    ] {
        let refused = put_blob(&served, &mut client, with("", user_meta)).unwrap_err();
        assert_made(
            &refused,
            Code::InvalidArgument,
            "PERSIA_INVALID_ARGUMENT",
            "33 user_meta entries, at most 32 allowed",
            what,
        );
    }

    // The store's limits: the embedded refusal of the same options, its code and its message.
    for (what, request) in [
        ("a mime of 256 bytes", with(&"m".repeat(256), vec![])),
        (
            "a mime that is not printable ASCII",
            with("text/plain\n", vec![]),
        ),
        ("a mime that is not ASCII", with("téxt/plain", vec![])),
        ("an empty key", with("", vec![entry("", "v")])),
        (
            "a key of 129 bytes",
            with("", vec![entry(&"k".repeat(129), "v")]),
        ),
        (
            "a value of 1025 bytes",
            with("", vec![entry("k", &"v".repeat(1025))]),
        ),
    ] {
        let same = twin.put(&request).unwrap_err();
        assert_eq!(same.code(), ErrorCode::InvalidArgument, "{what}: {same}");
        let refused = put_blob(&served, &mut client, request).unwrap_err();
        assert_refused(
            &refused,
            Code::InvalidArgument,
            "PERSIA_INVALID_ARGUMENT",
            &same,
            what,
        );
    }
    assert_eq!(
        served.stats(&mut client).manifest_seq,
        seq,
        "no PutBlob moved the seq"
    );
    // A `Commit` after the blobs has nothing to flush: a blob is not a write of the memtable.
    assert_eq!(served.commit(&mut client), seq);

    drop(client);
    served.stop();
}

/// The refusals of `GetBlob`, one case for each row of SPEC §12.2, and the order between them: `min_seq`, the
/// absent reference, the id's form, the count of the annotations and a key given twice, the value rules of SPEC
/// §9.1, the cap, then the read.
#[test]
#[allow(clippy::too_many_lines)] // one table of refusals, a block of cases for each row of SPEC §12.2
fn get_blob_refusals_map_to_their_codes_in_the_specs_order() {
    let served = Served::start(OpenOptions::new());
    let mut client = served.client();
    let seq = served.stats(&mut client).manifest_seq;
    let data = bytes(300_000, 10);
    let mut request = of(&data);
    request.mime = "text/plain".to_owned();
    request.user_meta = vec![entry("k", "v")];
    let held = stored(&served, &mut client, request);
    assert!(get_blob(&served, &mut client, Some(&held), seq).is_ok());
    let changed = |change: &dyn Fn(&mut proto::BlobRef)| {
        let mut reference = held.clone();
        change(&mut reference);
        reference
    };
    let broken = changed(&|r| {
        r.blob_id = "nope".to_owned();
        r.size = u64::MAX;
        r.chunk_size = 0;
        r.mime = String::new();
    });

    // `min_seq` above the newest commit, first: also with no reference, a broken one, and one over the cap.
    let over = changed(&|r| r.size = 16_777_217);
    for reference in [None, Some(&broken), Some(&over), Some(&held)] {
        for min_seq in [seq + 1, u64::MAX] {
            let ahead = get_blob(&served, &mut client, reference, min_seq).unwrap_err();
            assert_eq!(ahead.code(), Code::Aborted, "{ahead}");
            assert_eq!(text(ahead.metadata(), ERROR_CODE), Some("PERSIA_CONFLICT"));
            let id = request_id(ahead.metadata());
            assert_eq!(
                ahead.message(),
                format!(
                    "PERSIA_CONFLICT: min_seq {min_seq} is above the newest commit of this node, {seq} \
                     (request id {id})"
                )
            );
        }
    }

    // No reference.
    let absent = get_blob(&served, &mut client, None, seq).unwrap_err();
    assert_made(
        &absent,
        Code::InvalidArgument,
        "PERSIA_INVALID_ARGUMENT",
        "a GetBlob request holds no blob_ref",
        "no reference",
    );

    // A `blob_id` that is not 64 lowercase hex digits: the service's own refusal, before every other fault of
    // the reference (`broken` has them all, and a size over the cap).
    let upper = held.blob_id.to_uppercase();
    for (what, reference, message) in [
        (
            "every fault at once",
            broken.clone(),
            "blob id must be 64 hex characters, got 4 bytes",
        ),
        (
            "no id",
            changed(&|r| r.blob_id = String::new()),
            "blob id must be 64 hex characters, got 0 bytes",
        ),
        (
            "63 digits",
            changed(&|r| r.blob_id.truncate(63)),
            "blob id must be 64 hex characters, got 63 bytes",
        ),
        (
            "65 digits",
            changed(&|r| r.blob_id.push('0')),
            "blob id must be 64 hex characters, got 65 bytes",
        ),
        (
            "a character that is not a hex digit, and a size over the cap",
            changed(&|r| {
                r.blob_id.replace_range(..1, "x");
                r.size = 1 << 40;
            }),
            "blob id has a byte that is not a lowercase hex digit at index 0",
        ),
    ] {
        let refused = get_blob(&served, &mut client, Some(&reference), seq).unwrap_err();
        assert_made(
            &refused,
            Code::InvalidArgument,
            "PERSIA_INVALID_ARGUMENT",
            &format!("invalid blob_id: {message}"),
            what,
        );
    }
    let refused = get_blob(
        &served,
        &mut client,
        Some(&changed(&|r| r.blob_id = upper.clone())),
        seq,
    );
    let refused = refused.unwrap_err();
    assert_eq!(
        refused.code(),
        Code::InvalidArgument,
        "upper case: {refused}"
    );
    assert!(
        refused
            .message()
            .starts_with("invalid blob_id: blob id has a byte"),
        "{refused}"
    );

    // 33 annotations, one more than a blob may have, with a chunk size of 0 and a size over the cap: the service's
    // own refusal, by the count, before the repeated key, the value rules and the cap. Under 33 keys, under 32
    // keys (a map of them would hold 32, and pass) and under one key, the answer is the same.
    let numbered = |count: usize| -> Vec<proto::MetaEntry> {
        (0..count).map(|n| entry(&format!("k{n}"), "v")).collect()
    };
    let mut shared = numbered(32);
    shared.push(entry("k0", "again"));
    for (what, user_meta) in [
        ("33 annotations", numbered(33)),
        ("33 annotations under 32 keys", shared),
        ("one key 33 times", vec![entry("k", "v"); 33]),
    ] {
        let many = changed(&|r| {
            r.user_meta.clone_from(&user_meta);
            r.chunk_size = 0;
            r.size = 1 << 40;
        });
        let refused = get_blob(&served, &mut client, Some(&many), seq).unwrap_err();
        assert_made(
            &refused,
            Code::InvalidArgument,
            "PERSIA_INVALID_ARGUMENT",
            "33 user_meta entries, at most 32 allowed",
            what,
        );
    }
    // 32 are a blob's most: the held blob reads through a reference that carries them.
    let most = changed(&|r| r.user_meta = numbered(32));
    let read = get_blob(&served, &mut client, Some(&most), seq).unwrap();
    assert!(read.data == data, "32 annotations: not the held blob");

    // A key given twice, with a size over the cap: the service's own refusal, before the value rules and the cap.
    let twice = changed(&|r| {
        r.user_meta = vec![entry("k", "v"), entry("k", "v")];
        r.chunk_size = 0;
        r.size = 1 << 40;
    });
    let refused = get_blob(&served, &mut client, Some(&twice), seq).unwrap_err();
    assert_made(
        &refused,
        Code::InvalidArgument,
        "PERSIA_INVALID_ARGUMENT",
        r#"user_meta has the key "k" twice"#,
        "a key twice",
    );
    // A key of 129 bytes twice: named by its length.
    let long = "k".repeat(129);
    let twice = changed(&|r| r.user_meta = vec![entry(&long, "v"), entry(&long, "v")]);
    let refused = get_blob(&served, &mut client, Some(&twice), seq).unwrap_err();
    assert_made(
        &refused,
        Code::InvalidArgument,
        "PERSIA_INVALID_ARGUMENT",
        "user_meta has a key of 129 bytes twice",
        "a key of 129 bytes twice",
    );

    // The value rules of SPEC §9.1: the refusal `persia::blob_ref` gives the same values, before the cap (each
    // of these has a size over it but the first three, which cannot).
    let id: persia::BlobId = held.blob_id.parse().unwrap();
    let meta = |entries: &[proto::MetaEntry]| -> BTreeMap<String, String> {
        entries
            .iter()
            .map(|e| (e.key.clone(), e.value.clone()))
            .collect()
    };
    for (what, reference) in [
        ("a size of 2^64 - 1", changed(&|r| r.size = u64::MAX)),
        ("a chunk size of 0", changed(&|r| r.chunk_size = 0)),
        (
            "a chunk size over 64 MiB",
            changed(&|r| r.chunk_size = (64 << 20) + 1),
        ),
        (
            "an empty mime",
            changed(&|r| {
                r.mime = String::new();
                r.size = 1 << 40;
            }),
        ),
        (
            "a mime of 256 bytes",
            changed(&|r| {
                r.mime = "m".repeat(256);
                r.size = 1 << 40;
            }),
        ),
        (
            "an empty key",
            changed(&|r| {
                r.user_meta = vec![entry("", "v")];
                r.size = 1 << 40;
            }),
        ),
        (
            "a value of 1025 bytes",
            changed(&|r| {
                r.user_meta = vec![entry("k", &"v".repeat(1025))];
                r.size = 1 << 40;
            }),
        ),
    ] {
        let same = persia::blob_ref(
            id,
            reference.size,
            reference.mime.clone(),
            reference.chunk_size,
            meta(&reference.user_meta),
        )
        .unwrap_err();
        assert_eq!(same.code(), ErrorCode::InvalidArgument, "{what}: {same}");
        let refused = get_blob(&served, &mut client, Some(&reference), seq).unwrap_err();
        assert_refused(
            &refused,
            Code::InvalidArgument,
            "PERSIA_INVALID_ARGUMENT",
            &same,
            what,
        );
    }

    // The cap: a well-formed reference whose size is over 16 MiB, for the blob the database holds and for one it
    // does not hold. Before the read, so never `NOT_FOUND`, and nothing was queued.
    let not_held = changed(&|r| r.blob_id = EMPTY_ID.to_owned());
    for (what, reference, size) in [
        ("the cap and one byte", over, 16_777_217_u64),
        (
            "a blob of 2^40 bytes",
            changed(&|r| r.size = 1 << 40),
            1 << 40,
        ),
        (
            "a blob the database does not hold, over the cap",
            changed(&|r| {
                r.blob_id = EMPTY_ID.to_owned();
                r.size = 16_777_217;
            }),
            16_777_217,
        ),
    ] {
        let refused = get_blob(&served, &mut client, Some(&reference), seq).unwrap_err();
        assert_made(
            &refused,
            Code::ResourceExhausted,
            "PERSIA_LIMIT",
            &format!("a blob of {size} bytes: a GetBlob message carries at most 16777216"),
            what,
        );
    }

    // The read. A well-formed reference the database does not hold, of the cap exactly and of the held blob's
    // size: the embedded `NOT_FOUND`.
    let embedded = on_disk(&served.path);
    for (what, reference) in [
        ("a blob the database does not hold", not_held),
        (
            "a blob the database does not hold, of the cap",
            changed(&|r| {
                r.blob_id = EMPTY_ID.to_owned();
                r.size = 16_777_216;
            }),
        ),
    ] {
        let same = embedded
            .get_blob_range(&as_embedded(&reference), 0..reference.size)
            .unwrap_err();
        assert_eq!(same.code(), ErrorCode::NotFound, "{what}: {same}");
        let refused = get_blob(&served, &mut client, Some(&reference), seq).unwrap_err();
        assert_refused(&refused, Code::NotFound, "PERSIA_NOT_FOUND", &same, what);
    }
    // The held blob asked with another size or another chunk size: the embedded `INVALID_ARGUMENT` (SPEC §9.6),
    // also for a size of the cap, which the server would otherwise have to read.
    for (what, reference) in [
        ("a byte less", changed(&|r| r.size -= 1)),
        ("a byte more", changed(&|r| r.size += 1)),
        ("the cap", changed(&|r| r.size = 16_777_216)),
        ("no byte", changed(&|r| r.size = 0)),
        ("another chunk size", changed(&|r| r.chunk_size = 1 << 20)),
    ] {
        let same = embedded
            .get_blob_range(&as_embedded(&reference), 0..reference.size)
            .unwrap_err();
        assert_eq!(same.code(), ErrorCode::InvalidArgument, "{what}: {same}");
        let refused = get_blob(&served, &mut client, Some(&reference), seq).unwrap_err();
        assert_refused(
            &refused,
            Code::InvalidArgument,
            "PERSIA_INVALID_ARGUMENT",
            &same,
            what,
        );
    }
    // `mime` and `user_meta` are checked for their form and compared with nothing: another `mime` and other
    // annotations read the blob.
    let relabelled = changed(&|r| {
        r.mime = "image/png".to_owned();
        r.user_meta = vec![entry("other", "x")];
    });
    let read = get_blob(&served, &mut client, Some(&relabelled), seq).unwrap();
    assert_eq!(read.data, data);
    assert_eq!(read.manifest_seq, seq);

    drop(client);
    served.stop();
}

/// One `PutBlob` of the differential test: bytes, a `mime`, annotations and sometimes an expected id.
fn drawn(rng: &mut Rng, earlier: &[Vec<u8>], twin: &Twin) -> proto::PutBlobRequest {
    // Bytes of an earlier blob once in four, so that puts meet a blob that is bound: over and under the 64 KiB a
    // blob is stored inline up to, and the empty blob.
    let data = match rng.below(8) {
        0 | 1 if !earlier.is_empty() => {
            let at = usize::try_from(rng.below(u64::try_from(earlier.len()).unwrap())).unwrap();
            earlier.get(at).cloned().unwrap()
        }
        2 => Vec::new(),
        3 | 4 => bytes(
            usize::try_from(65_000 + rng.below(140_000)).unwrap(),
            rng.next(),
        ),
        _ => bytes(usize::try_from(rng.below(3000)).unwrap(), rng.next()),
    };
    let mime = match rng.below(10) {
        0..4 => String::new(),
        4..8 => "text/plain".to_owned(),
        8 => "m".repeat(256),
        _ => "not\tprintable".to_owned(),
    };
    // Up to three annotations; once in sixteen calls more than a blob may have, 33 to 36, which the server counts
    // before it looks at a key.
    let count = match rng.below(16) {
        0 => 33 + rng.below(4),
        _ => rng.below(4),
    };
    let user_meta = (0..count)
        .map(|n| {
            // Most keys are an entry's own; a few are one two entries can share, or one the store refuses.
            let key = match rng.below(24) {
                0 => String::new(),
                1 => "k".repeat(129),
                2..6 => "shared".to_owned(),
                _ => format!("key-{n}"),
            };
            let value = "v".repeat(usize::try_from(rng.below(40) * rng.below(40)).unwrap());
            entry(&key, &value)
        })
        .collect();
    let expected_blob_id = match rng.below(6) {
        0 => Some(twin.reference(&data).blob_id().to_string()),
        1 => Some(EMPTY_ID.replace('e', "f")),
        _ => None,
    };
    proto::PutBlobRequest {
        data,
        mime,
        user_meta,
        expected_blob_id,
    }
}

/// Call `n` of the differential test. The first three are fixed in kind, with nothing but their bytes, so that both
/// sides answer them under every seed: the empty blob, a blob under the 64 KiB a blob is bound in one step up to,
/// and one over it. The fourth has 33 annotations under 32 keys, which the server refuses by their count under
/// every seed. The test's assertions on what its sequence held then depend on no draw. The others are [`drawn`].
fn call(n: usize, rng: &mut Rng, earlier: &[Vec<u8>], ids: &Twin) -> proto::PutBlobRequest {
    match n {
        0 => of(&[]),
        1 => of(&bytes(2_000, rng.next())),
        2 => of(&bytes(70_000, rng.next())),
        3 => proto::PutBlobRequest {
            user_meta: (0..33)
                .map(|at| entry(&format!("key-{}", at % 32), "v"))
                .collect(),
            ..of(&bytes(1_000, rng.next()))
        },
        _ => drawn(rng, earlier, ids),
    }
}

/// The first key that `entries` give a second time, if any: the one the server names when it refuses them.
fn repeated_key(entries: &[proto::MetaEntry]) -> Option<&str> {
    entries.iter().enumerate().find_map(|(at, entry)| {
        let earlier = entries.iter().take(at);
        earlier
            .into_iter()
            .any(|before| before.key == entry.key)
            .then_some(entry.key.as_str())
    })
}

/// The message of the server's own refusal of `entries`, if they break one of its two rules (SPEC §12.2), in the
/// server's order. First the count: more than 32 annotations, whatever their keys; the embedded builder counts the
/// keys it kept, which can be fewer, and only once it holds them all. Then a key given twice, which the embedded
/// builder does not refuse (it keeps a key's last value): quoted, or named by its length when it is over 128 bytes.
fn annotations_refused(entries: &[proto::MetaEntry]) -> Option<String> {
    let annotations = entries.len();
    if annotations > 32 {
        return Some(format!(
            "{annotations} user_meta entries, at most 32 allowed"
        ));
    }
    let key = repeated_key(entries)?;
    Some(if key.len() > 128 {
        format!("user_meta has a key of {} bytes twice", key.len())
    } else {
        format!("user_meta has the key {key:?} twice")
    })
}

/// The blob calls against the embedded API (SPEC §12.2): a seeded sequence of `PutBlob`s, each answered as the
/// embedded `put_blob` of the same bytes and options answers on a database of its own: the reference field by
/// field (the id, the size, the chunk size, the `mime`, the annotations), or the embedded code and message. Two
/// refusals are the server's own here, and the test models them by its rule: more than 32 annotations, by their
/// count, and then a key given twice. Then every blob is read through `GetBlob`, and its bytes are those the
/// embedded `get_blob_range` reads from the served database's file and from the other database.
///
/// The sequence is drawn from [`Rng`], seeded by [`seed`] (`PERSIA_SYSTEM_SEED=<n>` replays a run), after four
/// calls whose kind is fixed (the empty blob, a small one, a larger one, and one of 33 annotations under 32 keys),
/// and every assertion names the seed and the call.
#[test]
fn the_blob_calls_answer_as_the_embedded_api_does() {
    const CALLS: usize = 60;
    let seed = seed();
    let mut rng = Rng::new(seed, 0xB10B);
    let served = Served::start(OpenOptions::new());
    let mut client = served.client();
    let twin = Twin::new();
    // A third database, for the ids alone: `drawn` must not store in `twin` what the call under test has not.
    let ids = Twin::new();

    let mut blobs: Vec<(proto::BlobRef, Vec<u8>)> = Vec::new();
    let mut earlier: Vec<Vec<u8>> = Vec::new();
    let (mut answered, mut refused, mut counted) = (0, 0, 0);
    for n in 0..CALLS {
        let request = call(n, &mut rng, &earlier, &ids);
        let context = format!(
            "seed {seed}, call {n}: {} bytes, mime {:?}, {} annotations, expected {:?}",
            request.data.len(),
            request.mime,
            request.user_meta.len(),
            request.expected_blob_id
        );
        let answer = put_blob(&served, &mut client, request.clone());
        // The server's own rules for the annotations, each refused before the embedded call, so that call is not
        // made on the other side either.
        if let Some(message) = annotations_refused(&request.user_meta) {
            assert_made(
                &answer.unwrap_err(),
                Code::InvalidArgument,
                "PERSIA_INVALID_ARGUMENT",
                &message,
                &context,
            );
            refused += 1;
            counted += usize::from(request.user_meta.len() > 32);
            continue;
        }
        match (answer, twin.put(&request)) {
            (Ok(answer), Ok(same)) => {
                let reference = answer.blob_ref.unwrap();
                assert_eq!(reference, as_proto(&same), "{context}");
                assert_eq!(
                    answer.expected_blob_id, request.expected_blob_id,
                    "{context}"
                );
                earlier.push(request.data.clone());
                blobs.push((reference, request.data));
                answered += 1;
            }
            (Err(status), Err(same)) => {
                assert_eq!(
                    text(status.metadata(), ERROR_CODE),
                    Some(same.code().as_str()),
                    "{context}: {status:?}"
                );
                assert_eq!(status.message(), same.message(), "{context}");
                refused += 1;
            }
            (served, embedded) => {
                panic!("{context}: the server {served:?}, the embedded API {embedded:?}")
            }
        }
    }
    // The sequence held answers and refusals, a request refused by the count of its annotations (the fourth
    // call), and answered blobs of each kind: the empty one, and one on each side of the 64 KiB threshold (the
    // first three calls).
    assert!(
        answered > CALLS / 4 && refused > CALLS / 20,
        "seed {seed}: {answered} answered, {refused} refused"
    );
    assert!(counted >= 1, "seed {seed}: no request over 32 annotations");
    let held = |kind: &dyn Fn(u64) -> bool| blobs.iter().any(|(reference, _)| kind(reference.size));
    assert!(held(&|size| size == 0), "seed {seed}: no empty blob");
    assert!(
        held(&|size| (1..=65_536).contains(&size)),
        "seed {seed}: no blob of at most 64 KiB"
    );
    assert!(
        held(&|size| size > 65_536),
        "seed {seed}: no blob over 64 KiB"
    );

    let on_disk = on_disk(&served.path);
    for (n, (reference, data)) in blobs.iter().enumerate() {
        let context = format!("seed {seed}, blob {n} of {} bytes", data.len());
        let read = get_blob(&served, &mut client, Some(reference), 0).unwrap();
        assert!(&read.data == data, "{context}: not the bytes that were put");
        let embedded = as_embedded(reference);
        let whole = 0..reference.size;
        let served_file = on_disk.get_blob_range(&embedded, whole.clone()).unwrap();
        assert!(
            read.data == served_file,
            "{context}: not the served file's bytes"
        );
        let other = twin.db.get_blob_range(&embedded, whole).unwrap();
        assert!(
            read.data == other,
            "{context}: not the other database's bytes"
        );
    }

    drop(client);
    served.stop();
    println!(
        "blob differential: seed {seed}, {CALLS} calls: {answered} answered, {refused} refused, {counted} of them \
         by the count of their annotations"
    );
}

/// A blob is durable when `PutBlob` answers (SPEC §12.2, §9.3), with no `Commit`: the server is stopped, the file
/// is opened again, and every blob reads back through the embedded API, byte for byte. A blob over the inline
/// threshold, one under it and the empty one, none named by a document. (The same after a `kill -9` is a system
/// test: `tests/system`.)
#[test]
fn a_blob_is_there_after_the_stop_with_no_commit() {
    let served = Served::start(OpenOptions::new());
    let mut client = served.client();
    let seq = served.stats(&mut client).manifest_seq;
    let blobs: Vec<(proto::BlobRef, Vec<u8>)> = [(300_000, 11), (5000, 12), (0, 13)]
        .into_iter()
        .map(|(len, stream)| {
            let data = bytes(len, stream);
            let answer = put_blob(&served, &mut client, of(&data)).unwrap();
            assert_eq!(answer.manifest_seq, seq, "a blob commits nothing");
            (answer.blob_ref.unwrap(), data)
        })
        .collect();
    // Before the stop, a read-only open of the served file already reads each: the answer did not wait for a
    // commit of the server's, and none was made.
    let reader = on_disk(&served.path);
    assert_eq!(reader.committed_seq().unwrap(), seq);
    for (reference, data) in &blobs {
        let read = reader.get_blob_range(&as_embedded(reference), 0..reference.size);
        assert!(&read.unwrap() == data, "before the stop");
    }
    drop(reader);

    drop(client);
    let (path, _notes, _dir) = served.stop();
    let db = Db::open(&path).unwrap();
    for (reference, data) in &blobs {
        let read = db.get_blob_range(&as_embedded(reference), 0..reference.size);
        assert!(&read.unwrap() == data, "after the stop");
    }
    db.close().unwrap();
}

/// A read-only database (SPEC §12.2): `GetBlob` reads a blob it holds, and `PutBlob` is refused as the embedded
/// API refuses it, `FAILED_PRECONDITION` with `PERSIA_READ_ONLY`. The request's own faults still come first: data
/// over the cap is a limit, and an id that is not one or a key given twice is invalid, whatever the database.
#[test]
fn a_read_only_database_serves_get_blob_and_refuses_put_blob() {
    // It sends a message of the cap and one byte: one large message at a time, as in `sizes`.
    let _one = one_large_message();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");
    let data = bytes(100_000, 14);
    let db = Db::open(&path).unwrap();
    db.create_collection_json(r#"{"name": "notes", "fields": {}}"#)
        .unwrap();
    let held = db
        .put_blob(&data[..], &PutBlobOptions::new().mime("text/plain"))
        .unwrap();
    db.close().unwrap();
    let runtime = Runtime::new();
    let read_only = OpenOptions::new().read_only(true);
    let db = runtime
        .block_on(AsyncDb::open_with(read_only, &path))
        .unwrap();
    let notes = db.collection("notes").unwrap();
    // What the embedded API says to the same put, on the handle the server gets.
    let embedded = runtime
        .block_on(db.put_blob(std::io::Cursor::new(data.clone()), PutBlobOptions::new()))
        .unwrap_err();
    assert_eq!(embedded.code(), ErrorCode::ReadOnly, "{embedded}");
    let served = Served::serve(runtime, db, notes, dir, path, Duration::MAX);
    let mut client = served.client();
    let seq = served.stats(&mut client).manifest_seq;

    let read = get_blob(&served, &mut client, Some(&as_proto(&held)), seq).unwrap();
    assert!(read.data == data, "not the bytes that were put");
    assert_eq!(read.manifest_seq, seq);

    // Bytes the database holds and bytes it does not: both refused, and the refusal is the embedded one.
    for bytes in [data.clone(), bytes(10, 15)] {
        let refused = put_blob(&served, &mut client, of(&bytes)).unwrap_err();
        assert_refused(
            &refused,
            Code::FailedPrecondition,
            "PERSIA_READ_ONLY",
            &embedded,
            "PutBlob on a read-only database",
        );
    }
    // The request's own faults are answered first, as on a read-write database (ADR-0079 item 10): each of these
    // would be `PERSIA_READ_ONLY` from a handler that asked the database before it looked at the request.
    let invalid = proto::PutBlobRequest {
        expected_blob_id: Some(String::new()),
        ..of(&data)
    };
    let refused = put_blob(&served, &mut client, invalid).unwrap_err();
    assert_made(
        &refused,
        Code::InvalidArgument,
        "PERSIA_INVALID_ARGUMENT",
        "invalid expected_blob_id: blob id must be 64 hex characters, got 0 bytes",
        "an empty expected id on a read-only database",
    );
    let twice = proto::PutBlobRequest {
        user_meta: vec![entry("k", "1"), entry("k", "2")],
        ..of(&data)
    };
    let refused = put_blob(&served, &mut client, twice).unwrap_err();
    assert_made(
        &refused,
        Code::InvalidArgument,
        "PERSIA_INVALID_ARGUMENT",
        r#"user_meta has the key "k" twice"#,
        "a key twice on a read-only database",
    );
    let refused = put_blob(&served, &mut client, of(&vec![0; 16_777_217])).unwrap_err();
    assert_made(
        &refused,
        Code::ResourceExhausted,
        "PERSIA_LIMIT",
        "blob data of 16777217 bytes: a PutBlob message carries at most 16777216",
        "the cap and one byte on a read-only database",
    );

    drop(client);
    served.stop();
}
