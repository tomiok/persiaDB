//! Fuzz the count of a request message's entries (ROADMAP 13.0.27, 13.0.34; SPEC §12.2 "Message sizes") against the
//! decoder: any bytes are counted without a panic, a message that decodes has as many entries as were counted, and no
//! count is more than its bytes can hold.
#![no_main]

use libfuzzer_sys::fuzz_target;
use persia_proto::v1::{GetBlobRequest, PutBlobRequest, PutRequest};
use prost::Message;

#[path = "../../crates/persia-proto/src/counts.rs"]
mod counts;

fuzz_target!(|data: &[u8]| {
    let documents = counts::put_documents(data);
    let put_blob = counts::put_blob_user_meta(data);
    let get_blob = counts::get_blob_user_meta(data);
    // An entry is a tag and a length at least.
    assert!(documents.max(put_blob).max(get_blob) <= data.len() / 2);
    if let Ok(put) = PutRequest::decode(data) {
        assert_eq!(documents, put.documents_json.len());
    }
    if let Ok(put) = PutBlobRequest::decode(data) {
        assert_eq!(put_blob, put.user_meta.len());
    }
    if let Ok(get) = GetBlobRequest::decode(data) {
        assert_eq!(
            get_blob,
            get.blob_ref.map_or(0, |blob_ref| blob_ref.user_meta.len())
        );
    }
});
