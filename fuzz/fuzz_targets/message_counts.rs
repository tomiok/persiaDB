//! Fuzz the count of a request message's entries (ROADMAP 13.0.27, 13.0.34; SPEC §12.2 "Message sizes") against the
//! decoder: any bytes are counted without a panic, a message that decodes has as many entries as were counted, one that
//! does not had filled no more when the decoder stopped, or one in a `blob_ref`, and no count is more than its bytes can hold.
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
    let agree = |counted: usize, held: usize, whole: bool, beyond: usize| {
        assert!(
            if whole {
                held == counted
            } else {
                held <= counted + beyond
            },
            "{held}, {counted}, {whole}"
        );
    };
    let mut put = PutRequest::default();
    let whole = put.merge(data).is_ok();
    agree(documents, put.documents_json.len(), whole, 0);
    let mut put = PutBlobRequest::default();
    let whole = put.merge(data).is_ok();
    agree(put_blob, put.user_meta.len(), whole, 0);
    let mut get = GetBlobRequest::default();
    let whole = get.merge(data).is_ok();
    let held = get.blob_ref.map_or(0, |blob_ref| blob_ref.user_meta.len());
    agree(get_blob, held, whole, 1);
});
