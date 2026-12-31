//! The entries of a request message, counted in its bytes before anything of it is decoded (SPEC §12.2 "Message
//! sizes"; ROADMAP 13.0.34).
//!
//! A decoded entry of a repeated field takes 24 bytes and more where its encoding may take two, so a message of empty
//! entries decodes to 13 to 25 times its length. A count costs one walk over the message's keys and lengths, and no
//! memory. The walk reads with `prost`'s own readers, so it sees the fields the decoder would.
//!
//! Untrusted bytes: a message that breaks off or does not parse is counted up to that point, which is as far as the
//! decoder would have filled its lists but for one entry: one that runs past the `blob_ref` around it is decoded before it
//! is refused. Nothing here says whether a message is valid: the decoder does.
//!
//! This file depends on `prost` alone, so that its fuzz target can include it (`fuzz/fuzz_targets/message_counts.rs`).

use prost::encoding::{DecodeContext, WireType, decode_key, decode_varint, skip_field};

/// `PutRequest.documents_json`.
const PUT_DOCUMENTS: u32 = 2;
/// `PutBlobRequest.user_meta`.
const PUT_BLOB_USER_META: u32 = 3;
/// `GetBlobRequest.blob_ref`, and `BlobRef.user_meta` in it.
const GET_BLOB_REF: u32 = 1;
const BLOB_REF_USER_META: u32 = 5;

/// How many documents the `PutRequest` in `message` holds.
pub(crate) fn put_documents(message: &[u8]) -> usize {
    count(message, PUT_DOCUMENTS)
}

/// How many `user_meta` entries the `PutBlobRequest` in `message` holds.
pub(crate) fn put_blob_user_meta(message: &[u8]) -> usize {
    count(message, PUT_BLOB_USER_META)
}

/// How many `user_meta` entries the `blob_ref` of the `GetBlobRequest` in `message` holds. The field is not repeated, but
/// a message may write it more than once, and the decoder then merges them into one that has the entries of all.
pub(crate) fn get_blob_user_meta(message: &[u8]) -> usize {
    let mut entries = 0_usize;
    each(message, GET_BLOB_REF, |blob_ref| {
        entries = entries.saturating_add(count(blob_ref, BLOB_REF_USER_META));
    });
    entries
}

/// How many times `message` has the length-delimited field `field`.
fn count(message: &[u8], field: u32) -> usize {
    let mut entries = 0_usize;
    each(message, field, |_| entries = entries.saturating_add(1));
    entries
}

/// Calls `found` with the bytes of each length-delimited field `field` of `message`, until its end or until it does not
/// parse. That is no earlier than the decoder stops in the same bytes, which also refuses a field of the wrong type.
fn each<'a>(mut message: &'a [u8], field: u32, mut found: impl FnMut(&'a [u8])) {
    while !message.is_empty() {
        let Ok((tag, wire_type)) = decode_key(&mut message) else {
            return;
        };
        if tag != field || wire_type != WireType::LengthDelimited {
            if skip_field(wire_type, tag, &mut message, DecodeContext::default()).is_err() {
                return;
            }
            continue;
        }
        let Ok(len) = decode_varint(&mut message) else {
            return;
        };
        let split = usize::try_from(len)
            .ok()
            .and_then(|len| message.split_at_checked(len));
        let Some((value, rest)) = split else {
            return;
        };
        found(value);
        message = rest;
    }
}
