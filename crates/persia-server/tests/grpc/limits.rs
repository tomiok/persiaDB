//! The message limits at lowered settings, over the channel (SPEC §12.2 "Message sizes", §14; ROADMAP 13.0.12): a
//! server started with a request limit or a response limit under the default, as the binary's `--max-request-bytes`
//! and `--max-response-bytes` set them. The defaults are in `sizes` and `blobs`.
//!
//! Every limit has a message of exactly the limit, which passes, and one a byte longer, which is refused,
//! `RESOURCE_EXHAUSTED` with `PERSIA_LIMIT`. The lengths are the encoded messages', measured with
//! `persia_proto::encoded_len`, the function the server measures its responses with. The numbers and the messages
//! are written out.

use tonic::Status;

use super::errors::{ERROR_CODE, request_id, text};
use super::put::{TITLED, bare, batch, put, put_count};
use super::sizes::assert_oversize;
use super::support::{parsed, sent};
use super::*;

/// A lowered limit: small enough that a message of it is built in a test at no cost, and above the flags' floor.
const LOWERED: u32 = 4_096;

/// The message `build` makes of a filler of some length, such that it encodes to exactly `target` bytes: the
/// filler's length is moved by what the message is off, which converges once the length of a length is stable.
#[track_caller]
fn sized<M>(target: usize, build: impl Fn(usize) -> M, measure: impl Fn(&M) -> usize) -> M {
    let mut filler = target;
    for _ in 0..8 {
        let message = build(filler);
        let encoded = measure(&message);
        if encoded == target {
            return message;
        }
        filler = (filler + target).checked_sub(encoded).unwrap();
    }
    panic!("no message of exactly {target} bytes");
}

/// `message` as a request that carries the client's own request id.
fn with_id<T>(message: T, id: &str) -> tonic::Request<T> {
    let mut request = tonic::Request::new(message);
    request
        .metadata_mut()
        .insert("x-request-id", id.parse().unwrap());
    request
}

/// A status of the service's own that is a limit: its code, its name, its whole message, and a request id.
#[track_caller]
fn assert_limit(refused: &Status, message: &str, what: &str) {
    assert_eq!(refused.code(), Code::ResourceExhausted, "{what}: {refused}");
    assert_eq!(
        text(refused.metadata(), ERROR_CODE),
        Some("PERSIA_LIMIT"),
        "{what}: {refused:?}"
    );
    assert_eq!(refused.message(), message, "{what}");
    assert!(!request_id(refused.metadata()).is_empty(), "{what}");
}

/// The ids of a search response's hits, in order.
fn hit_ids(response_json: &str) -> Vec<String> {
    let response = parsed(response_json);
    let hits = response.get("hits").unwrap().as_array().unwrap();
    hits.iter()
        .map(|hit| {
            let document = hit.get("document").unwrap();
            document.get("id").unwrap().as_str().unwrap().to_owned()
        })
        .collect()
}

fn get_request(id_len: usize) -> proto::GetRequest {
    proto::GetRequest {
        collection: "notes".to_owned(),
        id: "i".repeat(id_len),
        min_seq: 0,
    }
}

fn search_request(len: usize) -> proto::SearchRequest {
    proto::SearchRequest {
        collection: "notes".to_owned(),
        // Spaces after a whole request: JSON whitespace, so the request is the same search at any length.
        request_json: format!(r#"{{"relax": false}}{}"#, " ".repeat(len)),
        min_seq: 0,
    }
}

fn put_blob_request(len: usize) -> proto::PutBlobRequest {
    proto::PutBlobRequest {
        data: vec![7; len],
        ..proto::PutBlobRequest::default()
    }
}

/// SPEC §12.2 "Message sizes": at a lowered request limit a unary request of exactly the limit reaches its handler,
/// and one a byte longer is refused before it, `RESOURCE_EXHAUSTED` with `PERSIA_LIMIT`, the call's own request id,
/// and a message that names the lowered limit and the flag. `Get`, `Search` and `PutBlob`: a read with a text, a
/// read with a request, and a write.
#[test]
fn a_lowered_request_limit_refuses_a_unary_message_one_byte_over_it() {
    let served = Served::start_limited(LOWERED, DEFAULT_MAX_RESPONSE_BYTES);
    let rt = &served.runtime;
    let mut client = served.client();
    let seq = served.stats(&mut client).manifest_seq;
    served.put("a");
    let get_len = |message: &proto::GetRequest| persia_proto::encoded_len(message);
    let search_len = |message: &proto::SearchRequest| persia_proto::encoded_len(message);
    let blob_len = |message: &proto::PutBlobRequest| persia_proto::encoded_len(message);

    // Exactly the limit: each handler answers as it does for such a request under any limit.
    let got = rt
        .block_on(client.get(sized(4_096, get_request, get_len)))
        .unwrap()
        .into_inner();
    assert_eq!((got.document_json, got.manifest_seq), (None, seq));
    let found = rt
        .block_on(client.search(sized(4_096, search_request, search_len)))
        .unwrap()
        .into_inner();
    assert_eq!(hit_ids(&found.response_json), ["a"]);
    let stored = rt
        .block_on(client.put_blob(sized(4_096, put_blob_request, blob_len)))
        .unwrap()
        .into_inner();
    // A `PutBlobRequest` of data alone is its data, a tag and a two-byte length.
    assert_eq!(stored.blob_ref.unwrap().size, 4_093);

    // One byte more: refused for the message's size, before any handler.
    let get = rt
        .block_on(client.get(with_id(sized(4_097, get_request, get_len), "limits-get")))
        .unwrap_err();
    let search = rt
        .block_on(client.search(with_id(
            sized(4_097, search_request, search_len),
            "limits-search",
        )))
        .unwrap_err();
    let put_blob = rt
        .block_on(client.put_blob(with_id(
            sized(4_097, put_blob_request, blob_len),
            "limits-put-blob",
        )))
        .unwrap_err();
    for (call, status, id) in [
        ("Get", get, "limits-get"),
        ("Search", search, "limits-search"),
        ("PutBlob", put_blob, "limits-put-blob"),
    ] {
        assert_oversize(&status, 4_096, call);
        assert_eq!(request_id(status.metadata()), id, "{call}");
        assert_eq!(put_count(&status), None, "{call}: no count outside Put");
        // Not the length the message declared.
        assert!(!status.message().contains("4097"), "{call}: {status}");
    }
    // The refused blob was not stored, and the server goes on.
    let refused_blob = Db::open(served.dir.path().join("twin.persia"))
        .unwrap()
        .put_blob(&[7_u8; 4_094][..], &PutBlobOptions::new())
        .unwrap();
    let missing = rt
        .block_on(client.get_blob(proto::GetBlobRequest {
            blob_ref: Some(proto::BlobRef {
                blob_id: refused_blob.blob_id().to_string(),
                size: refused_blob.size(),
                mime: refused_blob.mime().to_owned(),
                chunk_size: refused_blob.chunk_size(),
                user_meta: Vec::new(),
            }),
            min_seq: 0,
        }))
        .unwrap_err();
    assert_eq!(missing.code(), Code::NotFound, "{missing}");
    assert_eq!(served.stats(&mut client).manifest_seq, seq);

    drop(client);
    served.stop();
}

/// A `notes` whose documents hold one stored value, `s`: what fills a `Put` message to the byte.
const STORED: &str = r#"{"name": "notes", "fields": {"s": {"type": "stored"}}}"#;

/// One message of a `Put` stream for `notes` that encodes to exactly `target` bytes: the document `id`, whose
/// stored string fills the message.
fn put_message(target: usize, id: &str) -> proto::PutRequest {
    let document = |filler: usize| format!(r#"{{"id":"{id}","s":"{}"}}"#, "f".repeat(filler));
    sized(
        target,
        |filler| batch("notes", &[document(filler)]),
        persia_proto::encoded_len,
    )
}

/// Whether `notes` has the document `id`, read through the embedded handle.
fn has(served: &Served, id: &str) -> bool {
    served
        .runtime
        .block_on(served.notes.get(id))
        .unwrap()
        .is_some()
}

/// SPEC §12.2 "Message sizes" and "Calls": in a `Put` stream a message of exactly the lowered limit is put, and one
/// a byte longer ends the stream with the service's refusal and the stream's count, as the first message (a count
/// of 0) and as a later one (the documents of the messages before it). Nothing of the refused message is put.
#[test]
fn a_lowered_request_limit_ends_a_put_stream_with_its_count() {
    let served = Served::start_limited_schema(STORED, LOWERED, DEFAULT_MAX_RESPONSE_BYTES);
    let rt = &served.runtime;
    let mut client = served.client();

    // Exactly the limit, twice in one stream: applied.
    let exact = vec![put_message(4_096, "exact1"), put_message(4_096, "exact2")];
    put(&served, &mut client, exact).unwrap();
    assert!(has(&served, "exact1") && has(&served, "exact2"));

    // The first message is a byte over: a count of 0.
    let first = vec![put_message(4_097, "first"), batch("notes", &[bare("next")])];
    let status = rt
        .block_on(client.put(with_id(sent(first), "limits-put-first")))
        .unwrap_err();
    assert_oversize(&status, 4_096, "the first message");
    assert_eq!(put_count(&status), Some("0"), "{status:?}");
    assert_eq!(request_id(status.metadata()), "limits-put-first");
    assert!(!status.message().contains("4097"), "{status}");
    assert!(!has(&served, "first") && !has(&served, "next"));

    // A later message is a byte over: the count of the two documents before it.
    let later = vec![
        batch("notes", &[bare("one")]),
        put_message(4_096, "two"),
        put_message(4_097, "over"),
        batch("notes", &[bare("after")]),
    ];
    let status = rt
        .block_on(client.put(with_id(sent(later), "limits-put-later")))
        .unwrap_err();
    assert_oversize(&status, 4_096, "a later message");
    assert_eq!(put_count(&status), Some("2"), "{status:?}");
    assert_eq!(request_id(status.metadata()), "limits-put-later");
    assert!(has(&served, "one") && has(&served, "two"));
    assert!(!has(&served, "over") && !has(&served, "after"));

    // The connection and the server go on.
    put(&served, &mut client, vec![batch("notes", &[bare("then")])]).unwrap();
    assert!(has(&served, "then"));

    drop(client);
    served.stop();
}

/// The document `id` of `notes` with a title of `filler` bytes, put through the embedded handle.
fn put_titled(served: &Served, id: &str, filler: usize) {
    let text = format!(r#"{{"id": "{id}", "title": "{}"}}"#, "t".repeat(filler));
    served
        .runtime
        .block_on(served.notes.put_json(text))
        .unwrap();
}

/// SPEC §12.2 "Message sizes": `Get` holds its response to the response limit. A `GetResponse` of exactly the
/// lowered limit is answered, with the embedded text, and one a byte longer is refused, `RESOURCE_EXHAUSTED` with
/// `PERSIA_LIMIT`: the message names the response's length, the limit and the flag.
#[test]
fn a_get_response_one_byte_over_the_response_limit_is_refused() {
    let served = Served::start_limited_schema(TITLED, DEFAULT_MAX_REQUEST_BYTES, LOWERED);
    let rt = &served.runtime;
    let mut client = served.client();
    let seq = served.stats(&mut client).manifest_seq;
    // What the server will answer for `id`, from the embedded handle: the response and its encoded length.
    let expected = |id: &str| {
        let response = proto::GetResponse {
            document_json: rt.block_on(served.notes.get_json(id)).unwrap(),
            manifest_seq: seq,
        };
        let encoded = persia_proto::encoded_len(&response);
        (response, encoded)
    };
    // A title sized so that the response is exactly `target` bytes: the text grows a byte for a byte of title.
    let fitted = |id: &str, target: usize| {
        put_titled(&served, id, target);
        let (_, encoded) = expected(id);
        put_titled(&served, id, 2 * target - encoded);
        let (response, encoded) = expected(id);
        assert_eq!(encoded, target, "{id}");
        response
    };

    let exact = fitted("exact", 4_096);
    let got = rt.block_on(client.get(get_of("exact"))).unwrap();
    assert_eq!(got.into_inner(), exact);

    fitted("over", 4_097);
    let refused = rt
        .block_on(client.get(with_id(get_of("over"), "limits-get-response")))
        .unwrap_err();
    assert_limit(
        &refused,
        "a Get response of 4097 bytes: the server sends at most 4096 (--max-response-bytes)",
        "Get",
    );
    assert_eq!(request_id(refused.metadata()), "limits-get-response");

    // A document that is not there, and the one within the limit, are still answered.
    let absent = rt.block_on(client.get(get_of("absent"))).unwrap();
    assert_eq!(absent.into_inner().document_json, None);
    rt.block_on(client.get(get_of("exact"))).unwrap();

    drop(client);
    served.stop();
}

fn get_of(id: &str) -> proto::GetRequest {
    proto::GetRequest {
        collection: "notes".to_owned(),
        id: id.to_owned(),
        min_seq: 0,
    }
}

/// SPEC §12.2 "Message sizes": `Search` holds its response to the response limit. A `SearchResponse` of exactly the
/// lowered limit is answered, with the embedded text, and one a byte longer is refused, `RESOURCE_EXHAUSTED` with
/// `PERSIA_LIMIT`: the message names the response's length, the limit, the flag and the client's levers. The levers
/// work: the same search with a `projection` that leaves the document out is answered.
#[test]
fn a_search_response_one_byte_over_the_response_limit_is_refused() {
    const WHOLE: &str = r#"{"relax": false}"#;
    let served = Served::start_limited_schema(TITLED, DEFAULT_MAX_REQUEST_BYTES, LOWERED);
    let rt = &served.runtime;
    let mut client = served.client();
    let seq = served.stats(&mut client).manifest_seq;
    let search_of = |request_json: &str| proto::SearchRequest {
        collection: "notes".to_owned(),
        request_json: request_json.to_owned(),
        min_seq: 0,
    };
    // What the server will answer now, from the embedded handle: the response and its encoded length.
    let expected = || {
        let found = rt.block_on(served.notes.search_json(WHOLE)).unwrap();
        let response = proto::SearchResponse {
            response_json: found.to_json().unwrap(),
            manifest_seq: seq,
        };
        let encoded = persia_proto::encoded_len(&response);
        (response, encoded)
    };
    // The one document, with a title sized so that the page is exactly `target` bytes. A put moves the cursor a
    // hit carries, so the title is fitted until the length holds.
    let fitted = |target: usize| {
        let mut filler = target;
        for _ in 0..8 {
            put_titled(&served, "only", filler);
            let (response, encoded) = expected();
            if encoded == target {
                return response;
            }
            filler = filler + target - encoded;
        }
        panic!("no page of exactly {target} bytes");
    };

    let exact = fitted(4_096);
    let found = rt.block_on(client.search(search_of(WHOLE))).unwrap();
    assert_eq!(found.into_inner(), exact);

    fitted(4_097);
    let refused = rt
        .block_on(client.search(with_id(search_of(WHOLE), "limits-search-response")))
        .unwrap_err();
    assert_limit(
        &refused,
        "a Search response of 4097 bytes: the server sends at most 4096 (--max-response-bytes); a smaller \
         limit or a projection in the request makes the page shorter",
        "Search",
    );
    assert_eq!(request_id(refused.metadata()), "limits-search-response");

    // The lever: the same page without its documents fits.
    let narrowed = r#"{"relax": false, "projection": "none"}"#;
    let found = rt
        .block_on(client.search(search_of(narrowed)))
        .unwrap()
        .into_inner();
    assert_eq!(hit_ids(&found.response_json), ["only"]);
    assert!(persia_proto::encoded_len(&found) < 4_096);

    drop(client);
    served.stop();
}

/// SPEC §12.2 "The blob cap": a response limit under 16 MiB and 16 bytes sets the cap 16 bytes under itself, for
/// both blob calls. `PutBlob` takes data of the cap and refuses a byte more; `GetBlob` reads the blob of the cap,
/// in a response within the limit, and refuses a reference whose `size` is a byte over the cap. Both refusals name
/// the size, the cap and the flag.
#[test]
fn a_lowered_response_limit_lowers_the_blob_cap_of_both_calls() {
    let served = Served::start_limited(DEFAULT_MAX_REQUEST_BYTES, LOWERED);
    let rt = &served.runtime;
    let mut client = served.client();

    let stored = rt
        .block_on(client.put_blob(put_blob_request(4_080)))
        .unwrap()
        .into_inner()
        .blob_ref
        .unwrap();
    assert_eq!(stored.size, 4_080);
    let refused = rt
        .block_on(client.put_blob(put_blob_request(4_081)))
        .unwrap_err();
    assert_limit(
        &refused,
        "blob data of 4081 bytes: a PutBlob message carries at most 4080 (16 bytes under \
         --max-response-bytes)",
        "PutBlob",
    );

    let get_blob = |blob_ref: proto::BlobRef| proto::GetBlobRequest {
        blob_ref: Some(blob_ref),
        min_seq: 0,
    };
    let read = rt
        .block_on(client.get_blob(get_blob(stored.clone())))
        .unwrap()
        .into_inner();
    assert_eq!(read.data, vec![7; 4_080]);
    assert!(persia_proto::encoded_len(&read) <= 4_096);
    let mut larger = stored;
    larger.size = 4_081;
    let refused = rt.block_on(client.get_blob(get_blob(larger))).unwrap_err();
    assert_limit(
        &refused,
        "a blob of 4081 bytes: a GetBlob message carries at most 4080 (16 bytes under \
         --max-response-bytes)",
        "GetBlob",
    );

    drop(client);
    served.stop();
}

/// SPEC §12.2 "Message sizes": only `Get`, `Search` and `GetBlob` are held to the response limit, so no write is
/// refused for its answer after it was applied. At the smallest response limit the flag takes, `CreateCollection`
/// answers a schema longer than the limit, `PutBlob` a reference longer than it, and `ListCollections` names that
/// are longer together; each was applied.
#[test]
fn no_write_is_refused_for_an_answer_over_the_response_limit() {
    let served = Served::start_limited(DEFAULT_MAX_REQUEST_BYTES, 1_024);
    let rt = &served.runtime;
    let mut client = served.client();

    // A schema of 40 fields: its stored text is over the limit.
    let fields: Vec<String> = (0..40)
        .map(|n| format!(r#""field_number_{n}": {{"type": "text", "stored": true}}"#))
        .collect();
    let schema_json = format!(r#"{{"name": "wide", "fields": {{{}}}}}"#, fields.join(", "));
    let created = rt
        .block_on(client.create_collection(proto::CreateCollectionRequest { schema_json }))
        .unwrap()
        .into_inner();
    assert!(persia_proto::encoded_len(&created) > 1_024);
    assert!(created.schema_json.contains("field_number_39"));

    // A reference with two annotations of 1 000 bytes each.
    let annotated = proto::PutBlobRequest {
        data: b"small".to_vec(),
        user_meta: ["first", "second"]
            .into_iter()
            .map(|key| proto::MetaEntry {
                key: key.to_owned(),
                value: "v".repeat(1_000),
            })
            .collect(),
        ..proto::PutBlobRequest::default()
    };
    let stored = rt
        .block_on(client.put_blob(annotated))
        .unwrap()
        .into_inner();
    assert!(persia_proto::encoded_len(&stored) > 1_024);
    assert_eq!(stored.blob_ref.unwrap().size, 5);

    // Twenty names of 60 bytes, beside `notes` and `wide`.
    for n in 0..20 {
        let schema_json = format!(r#"{{"name": "{}_{n:02}", "fields": {{}}}}"#, "c".repeat(57));
        rt.block_on(client.create_collection(proto::CreateCollectionRequest { schema_json }))
            .unwrap();
    }
    let listed = rt
        .block_on(client.list_collections(proto::ListCollectionsRequest { min_seq: 0 }))
        .unwrap()
        .into_inner();
    assert_eq!(listed.names.len(), 22);
    assert!(persia_proto::encoded_len(&listed) > 1_024);

    // The three bounded responses are held to it on the same server: a blob over the cap of 1 008 bytes.
    let refused = rt
        .block_on(client.put_blob(put_blob_request(1_009)))
        .unwrap_err();
    assert_limit(
        &refused,
        "blob data of 1009 bytes: a PutBlob message carries at most 1008 (16 bytes under \
         --max-response-bytes)",
        "PutBlob",
    );

    drop(client);
    served.stop();
}

/// SPEC §12.2 "Calls": a `Put` message holds at most 10 000 documents. One of 10 000 is put; one of 10 001 is
/// refused by its count, `RESOURCE_EXHAUSTED` with `PERSIA_LIMIT`, with the count of the stream's earlier
/// messages, and none of its documents is put. (That the refusal comes before the write gate is a unit test of
/// `src/service.rs`, where the gate can be held.)
#[test]
fn a_put_message_of_10_001_documents_is_refused_with_the_streams_count() {
    let served = Served::start(OpenOptions::new());
    let rt = &served.runtime;
    let mut client = served.client();
    let documents = |prefix: &str, count: usize| -> Vec<String> {
        (0..count).map(|n| bare(&format!("{prefix}{n}"))).collect()
    };

    put(
        &served,
        &mut client,
        vec![batch("notes", &documents("at", 10_000))],
    )
    .unwrap();
    assert!(has(&served, "at0") && has(&served, "at9999"));

    let messages = vec![
        batch("notes", &documents("before", 2)),
        batch("notes", &documents("over", 10_001)),
        batch("notes", &documents("after", 1)),
    ];
    let status = rt
        .block_on(client.put(with_id(sent(messages), "limits-put-documents")))
        .unwrap_err();
    assert_limit(
        &status,
        "a Put message of 10001 documents: a message holds at most 10000",
        "10 001 documents",
    );
    assert_eq!(put_count(&status), Some("2"), "{status:?}");
    assert_eq!(request_id(status.metadata()), "limits-put-documents");
    assert!(has(&served, "before0") && has(&served, "before1"));
    assert!(!has(&served, "over0") && !has(&served, "over10000") && !has(&served, "after0"));

    // Also for a collection that does not exist: the count is checked before the collection is looked up.
    let status = put(
        &served,
        &mut client,
        vec![batch("no-such-collection", &documents("x", 10_001))],
    )
    .unwrap_err();
    assert_limit(
        &status,
        "a Put message of 10001 documents: a message holds at most 10000",
        "10 001 documents for no collection",
    );
    assert_eq!(put_count(&status), Some("0"), "{status:?}");

    drop(client);
    served.stop();
}
