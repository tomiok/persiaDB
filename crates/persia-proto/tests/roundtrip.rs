//! The generated messages round-trip through the protobuf encoding (ROADMAP 13.0.2), and the wire keeps what SPEC §12.2
//! promises: a missing document is distinct from an empty one, a blob's annotations keep their order and repeats
//! (the server, not the decoder, refuses a repeated key), an expected blob id that was not sent is distinct from an
//! empty one, and the largest `PutBlobRequest` the blob cap allows fits the server's receive limit (ROADMAP 13.0.7).

#![allow(clippy::unwrap_used)]

use persia_proto::v1::{
    BlobRef, GetBlobRequest, GetBlobResponse, GetResponse, MetaEntry, PutBlobRequest,
    PutBlobResponse, PutRequest, SearchRequest, StatsResponse,
};
use proptest::prelude::*;
use prost::Message;

fn round_trip<M: Message + Default + PartialEq + std::fmt::Debug>(message: &M) {
    let bytes = message.encode_to_vec();
    assert_eq!(&M::decode(bytes.as_slice()).unwrap(), message);
}

fn meta() -> impl Strategy<Value = Vec<MetaEntry>> {
    prop::collection::vec(
        (".{0,8}", ".{0,8}").prop_map(|(key, value)| MetaEntry { key, value }),
        0..4,
    )
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 64, ..ProptestConfig::default() })]

    #[test]
    fn put_and_search_requests_round_trip(collection in ".{0,12}", documents in prop::collection::vec(".{0,40}", 0..4),
                                          request in ".{0,40}", min_seq in any::<u64>()) {
        round_trip(&PutRequest { collection: collection.clone(), documents_json: documents });
        round_trip(&SearchRequest { collection, request_json: request, min_seq });
    }

    #[test]
    fn get_responses_keep_presence(document in prop::option::of(".{0,40}"), manifest_seq in any::<u64>()) {
        round_trip(&GetResponse { document_json: document, manifest_seq });
    }

    #[test]
    fn blobs_round_trip(data in prop::collection::vec(any::<u8>(), 0..64), mime in ".{0,12}", user_meta in meta(),
                        size in any::<u64>(), chunk_size in any::<u32>(),
                        expected in prop::option::of(".{0,70}"), echoed in prop::option::of(".{0,70}")) {
        round_trip(&PutBlobRequest {
            data: data.clone(),
            mime: mime.clone(),
            user_meta: user_meta.clone(),
            expected_blob_id: expected,
        });
        let blob_ref = BlobRef { blob_id: "ab".repeat(32), size, mime, chunk_size, user_meta };
        round_trip(&blob_ref);
        round_trip(&PutBlobResponse {
            blob_ref: Some(blob_ref.clone()),
            manifest_seq: size,
            expected_blob_id: echoed,
        });
        round_trip(&GetBlobRequest { blob_ref: Some(blob_ref), min_seq: size });
        round_trip(&GetBlobResponse { data, manifest_seq: size });
    }
}

#[test]
fn a_missing_document_differs_from_an_empty_one() {
    let missing = GetResponse::default().encode_to_vec();
    let empty = GetResponse {
        document_json: Some(String::new()),
        manifest_seq: 0,
    }
    .encode_to_vec();
    assert_ne!(missing, empty);
    assert_eq!(
        GetResponse::decode(missing.as_slice())
            .unwrap()
            .document_json,
        None
    );
    assert_eq!(
        GetResponse::decode(empty.as_slice()).unwrap().document_json,
        Some(String::new())
    );
}

/// The expected blob id keeps its presence in both messages (SPEC §12.2 "Evolution"): a request that sent none asks
/// for no check, while an empty one is a text the server refuses; a response that echoes none says that the server
/// checked none. An older peer skips the field: a message without it decodes, and the field reads as absent.
#[test]
fn an_expected_blob_id_that_was_not_sent_differs_from_an_empty_one() {
    let unsent = PutBlobRequest::default().encode_to_vec();
    let empty = PutBlobRequest {
        expected_blob_id: Some(String::new()),
        ..PutBlobRequest::default()
    }
    .encode_to_vec();
    assert_ne!(unsent, empty);
    // Field 4, a length-delimited value of no bytes.
    assert_eq!(empty, [0x22, 0x00]);
    let decoded = |bytes: &[u8]| PutBlobRequest::decode(bytes).unwrap().expected_blob_id;
    assert_eq!(decoded(&unsent), None);
    assert_eq!(decoded(&empty), Some(String::new()));

    let unchecked = PutBlobResponse::default().encode_to_vec();
    let echoed = PutBlobResponse {
        expected_blob_id: Some("ab".repeat(32)),
        ..PutBlobResponse::default()
    }
    .encode_to_vec();
    // Field 3 of the response: a tag, a length of 64, the 64 digits. The echo costs 66 bytes.
    assert_eq!(echoed.len(), 66);
    assert_eq!(echoed.first_chunk(), Some(&[0x1a, 64]));
    let decoded = |bytes: &[u8]| PutBlobResponse::decode(bytes).unwrap().expected_blob_id;
    assert_eq!(decoded(&unchecked), None);
    assert_eq!(decoded(&echoed), Some("ab".repeat(32)));

    // A peer that knows neither field: a request with field 4 reads as one without it there, and a response
    // from such a server has no field 3. Here: the fields are skipped by a message that has other numbers.
    let request = PutBlobRequest {
        data: vec![1, 2, 3],
        expected_blob_id: Some("ab".repeat(32)),
        ..PutBlobRequest::default()
    };
    // `GetBlobResponse` has `bytes data = 1` and no field 4: it reads the data and skips the id.
    let older = GetBlobResponse::decode(request.encode_to_vec().as_slice()).unwrap();
    assert_eq!((older.data, older.manifest_seq), (vec![1, 2, 3], 0));
}

/// The blob cap is 16 MiB of data (SPEC §12.2; ROADMAP 13.0.7), and the server reads a message of at most 17 MiB.
/// The longest request the cap allows (data of the cap, the longest `mime`, 32 annotations with the longest keys and
/// values of SPEC §9.1, and an expected id) encodes to 16 814 697 bytes, under that limit: no request the cap allows
/// is refused by the transport first. The numbers are written out, as `persia-server` has them.
#[test]
fn the_largest_put_blob_request_fits_the_receive_limit() {
    let request = PutBlobRequest {
        data: vec![0; 16 << 20],
        mime: "m".repeat(255),
        user_meta: (0..32)
            .map(|n| MetaEntry {
                key: format!("{n:0>128}"),
                value: "v".repeat(1024),
            })
            .collect(),
        expected_blob_id: Some("ab".repeat(32)),
    };
    assert_eq!(request.encoded_len(), 16_814_697);
    assert!(request.encoded_len() <= 17 << 20);
    // The data alone: a tag, a four-byte length, the bytes. One byte of data more is one byte of message more.
    let data = PutBlobRequest {
        data: vec![0; 16 << 20],
        ..PutBlobRequest::default()
    };
    assert_eq!(data.encoded_len(), 16_777_221);
}

/// The longest `GetBlobResponse` (SPEC §12.2 "Message sizes"; ROADMAP 13.0.7): data of the blob cap, 16 MiB, and the
/// largest `manifest_seq` encode to 16 777 232 bytes: a tag, a four-byte length and the bytes, then a tag and the ten
/// bytes of the longest varint. A client's receive limit must admit that to read every blob `GetBlob` returns, and
/// 17 MiB does. The number is written out, as SPEC §12.2 and `persia.proto` state it.
#[test]
fn the_largest_get_blob_response_is_16_777_232_bytes() {
    let longest = GetBlobResponse {
        data: vec![0; 16 << 20],
        manifest_seq: u64::MAX,
    };
    assert_eq!(longest.encoded_len(), 16_777_232);
    assert!(longest.encoded_len() <= 17 << 20);
    // With a seq under 128, which is one byte: nine bytes fewer.
    let usual = GetBlobResponse {
        manifest_seq: 1,
        ..longest
    };
    assert_eq!(usual.encoded_len(), 16_777_223);
}

/// What a blob message of nothing but annotations costs once it is decoded (SPEC §12.2 "Message sizes"): an entry
/// with no key and no value is 2 bytes of a `PutBlobRequest` or of a `BlobRef`, a tag and a length of 0, and decodes
/// to one `MetaEntry`, 48 bytes on a 64-bit target (two `String`s): 24 times its bytes on the wire.
#[test]
fn an_empty_annotation_is_two_bytes_on_the_wire() {
    let entries = vec![MetaEntry::default(); 1000];
    let request = PutBlobRequest {
        user_meta: entries.clone(),
        ..PutBlobRequest::default()
    };
    assert_eq!(request.encoded_len(), 2000);
    let decoded = PutBlobRequest::decode(request.encode_to_vec().as_slice()).unwrap();
    assert_eq!(decoded.user_meta.len(), 1000);
    let reference = BlobRef {
        user_meta: entries,
        ..BlobRef::default()
    };
    assert_eq!(reference.encoded_len(), 2000);
    #[cfg(target_pointer_width = "64")]
    assert_eq!(size_of::<MetaEntry>(), 48);
}

#[test]
fn a_repeated_annotation_key_reaches_the_server() {
    // A protobuf map would keep only the last value; repeated entries keep both, so the server can refuse the repeat
    // (SPEC §12.2, ADR-0079 decision 2).
    let blob = BlobRef {
        user_meta: vec![
            MetaEntry {
                key: "k".into(),
                value: "1".into(),
            },
            MetaEntry {
                key: "k".into(),
                value: "2".into(),
            },
        ],
        ..BlobRef::default()
    };
    let decoded = BlobRef::decode(blob.encode_to_vec().as_slice()).unwrap();
    assert_eq!(decoded.user_meta.len(), 2);
}

#[test]
fn stats_carry_the_block_cache_counters() {
    let stats = StatsResponse {
        manifest_seq: 7,
        block_cache: Some(persia_proto::v1::BlockCacheStats {
            hits: 1,
            misses: 2,
            entries: 3,
            bytes: 4,
            capacity: 5,
        }),
    };
    round_trip(&stats);
}

/// The blob cap's arithmetic (SPEC §12.2 "Message sizes"; ROADMAP 13.0.12): a `GetBlobResponse` is at most 16 bytes
/// longer than its data, whatever the data's length up to 16 MiB and whatever the seq, so data of at most "the
/// response limit less 16 bytes" fits a response of that limit. Measured through `persia_proto::encoded_len`, the
/// function the server measures its responses with, at each length where the data's length takes one byte more.
#[test]
fn a_get_blob_response_is_at_most_16_bytes_longer_than_its_data() {
    for bytes in [
        0,
        1,
        127,
        128,
        1_008,
        16_383,
        16_384,
        2_097_151,
        2_097_152,
        16 << 20,
    ] {
        let response = GetBlobResponse {
            data: vec![0; bytes],
            manifest_seq: u64::MAX,
        };
        let encoded = persia_proto::encoded_len(&response);
        assert_eq!(encoded, response.encode_to_vec().len(), "{bytes}");
        assert!(encoded <= bytes + 16, "{bytes}: {encoded}");
    }
    // The bound is met: 16 bytes exactly from 2 MiB of data on, where the length takes four bytes.
    let longest = GetBlobResponse {
        data: vec![0; 2_097_152],
        manifest_seq: u64::MAX,
    };
    assert_eq!(persia_proto::encoded_len(&longest), 2_097_152 + 16);
}
