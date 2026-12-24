//! The generated messages round-trip through the protobuf encoding (ROADMAP 13.0.2), and the wire keeps what SPEC §12.2
//! promises: a missing document is distinct from an empty one, and a blob's annotations keep their order and repeats
//! (the server, not the decoder, refuses a repeated key).

#![allow(clippy::unwrap_used)]

use persia_proto::v1::{
    BlobRef, GetBlobRequest, GetResponse, MetaEntry, PutBlobRequest, PutRequest, SearchRequest,
    StatsResponse,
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
                        size in any::<u64>(), chunk_size in any::<u32>()) {
        round_trip(&PutBlobRequest { data, mime: mime.clone(), user_meta: user_meta.clone() });
        let blob_ref = BlobRef { blob_id: "ab".repeat(32), size, mime, chunk_size, user_meta };
        round_trip(&blob_ref);
        round_trip(&GetBlobRequest { blob_ref: Some(blob_ref), min_seq: size });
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
