//! Fuzz the decoding of every request message of `persia.proto` (ROADMAP 13.0.27; SPEC §12.2): any bytes are a message or
//! an error, never a panic, and a message that decodes is the one its own encoding decodes to.
//!
//! The first byte picks the message, so that a mutation keeps to one.
#![no_main]

use libfuzzer_sys::fuzz_target;
use persia_proto::v1 as proto;
use prost::Message;

fn check<M: Message + Default + PartialEq>(bytes: &[u8]) {
    let Ok(message) = M::decode(bytes) else {
        return;
    };
    let encoded = message.encode_to_vec();
    assert_eq!(persia_proto::encoded_len(&message), encoded.len());
    assert!(M::decode(encoded.as_slice()).is_ok_and(|again| again == message));
}

fuzz_target!(|data: &[u8]| {
    let Some((pick, bytes)) = data.split_first() else {
        return;
    };
    match pick % 11 {
        0 => check::<proto::CreateCollectionRequest>(bytes),
        1 => check::<proto::ListCollectionsRequest>(bytes),
        2 => check::<proto::DropCollectionRequest>(bytes),
        3 => check::<proto::PutRequest>(bytes),
        4 => check::<proto::DeleteRequest>(bytes),
        5 => check::<proto::GetRequest>(bytes),
        6 => check::<proto::SearchRequest>(bytes),
        7 => check::<proto::PutBlobRequest>(bytes),
        8 => check::<proto::GetBlobRequest>(bytes),
        9 => check::<proto::CommitRequest>(bytes),
        _ => check::<proto::StatsRequest>(bytes),
    }
});
