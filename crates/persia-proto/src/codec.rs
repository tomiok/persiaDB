//! The codec of the generated code (SPEC §12.2 "Message sizes"; ROADMAP 13.0.34; ADR-0079 item 11): prost's, with one
//! check before it decodes a request that holds a list.
//!
//! The transport hands a codec one whole message at a time, and prost decodes all of it: no check of a handler bounds
//! what that takes. [`Codec`] counts the entries of the three messages that have a list a client can fill
//! ([`counts`](crate::counts)) and refuses one over its cap, so the decoder never sees it. The refusal is the one the
//! handler makes, code, text and `persia-error-code`, since a client cannot tell and need not know which of the two
//! counted. The handlers keep their checks: a codec is what a transport is given, not a rule of the protocol.
//!
//! The generated client uses the codec too. It decodes responses, which are none of the three messages, so nothing of a
//! client changes.

use std::any::TypeId;

use prost::Message;
use prost::bytes::Buf as _;
use tonic::codec::{BufferSettings, DecodeBuf, Decoder};
use tonic::metadata::MetadataValue;
use tonic::{Code, Status};
use tonic_prost::ProstCodec;

use crate::v1::{GetBlobRequest, PutBlobRequest, PutRequest};
use crate::{MAX_PUT_DOCUMENTS, MAX_USER_META_ENTRIES, counts};

/// prost's codec, with the counts checked before a message is decoded.
pub(crate) struct Codec<T, U>(ProstCodec<T, U>);

impl<T, U> Default for Codec<T, U> {
    fn default() -> Self {
        Self(ProstCodec::default())
    }
}

impl<T, U> tonic::codec::Codec for Codec<T, U>
where
    T: Message + Send + 'static,
    U: Message + Default + Send + 'static,
{
    type Encode = T;
    type Decode = U;
    type Encoder = <ProstCodec<T, U> as tonic::codec::Codec>::Encoder;
    type Decoder = Counted<<ProstCodec<T, U> as tonic::codec::Codec>::Decoder>;

    fn encoder(&mut self) -> Self::Encoder {
        self.0.encoder()
    }

    fn decoder(&mut self) -> Self::Decoder {
        Counted(self.0.decoder())
    }
}

/// A decoder that refuses a message over its cap before `D` decodes it.
#[derive(Debug)]
pub(crate) struct Counted<D>(D);

impl<D> Decoder for Counted<D>
where
    D: Decoder<Error = Status>,
    D::Item: 'static,
{
    type Item = D::Item;
    type Error = Status;

    fn decode(&mut self, message: &mut DecodeBuf<'_>) -> Result<Option<D::Item>, Status> {
        // The transport keeps a message in one piece. Were it ever in several, the first is counted, and the handlers'
        // own checks still refuse what is over a cap.
        admit::<D::Item>(message.chunk())?;
        self.0.decode(message)
    }

    fn buffer_settings(&self) -> BufferSettings {
        self.0.buffer_settings()
    }
}

/// Refuses `message`, the encoding of an `M`, when it holds more entries than an `M` may.
fn admit<M: 'static>(message: &[u8]) -> Result<(), Status> {
    let of = TypeId::of::<M>();
    if of == TypeId::of::<PutRequest>() {
        let count = counts::put_documents(message);
        if count > MAX_PUT_DOCUMENTS {
            return Err(refusal(
                Code::ResourceExhausted,
                "PERSIA_LIMIT",
                format!(
                    "a Put message of {count} documents: a message holds at most {MAX_PUT_DOCUMENTS}"
                ),
            ));
        }
        return Ok(());
    }
    let count = if of == TypeId::of::<PutBlobRequest>() {
        counts::put_blob_user_meta(message)
    } else if of == TypeId::of::<GetBlobRequest>() {
        counts::get_blob_user_meta(message)
    } else {
        return Ok(());
    };
    if count > MAX_USER_META_ENTRIES {
        return Err(refusal(
            Code::InvalidArgument,
            "PERSIA_INVALID_ARGUMENT",
            format!("{count} user_meta entries, at most {MAX_USER_META_ENTRIES} allowed"),
        ));
    }
    Ok(())
}

/// A refusal as the service makes its own (SPEC §12.2 "Errors"): `name` under `persia-error-code`.
fn refusal(code: Code, name: &'static str, text: String) -> Status {
    let mut status = Status::new(code, text);
    status
        .metadata_mut()
        .insert("persia-error-code", MetadataValue::from_static(name));
    status
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)] // Tests: inputs are fixed.

    use proptest::prelude::*;

    use super::*;
    use crate::v1::{BlobRef, GetRequest, MetaEntry, PutBlobResponse};

    fn entry(key: &str) -> MetaEntry {
        MetaEntry {
            key: key.to_owned(),
            value: String::new(),
        }
    }

    fn blob_ref(entries: usize) -> BlobRef {
        BlobRef {
            blob_id: "id".to_owned(),
            user_meta: vec![entry(""); entries],
            ..BlobRef::default()
        }
    }

    fn put(documents: usize) -> Vec<u8> {
        PutRequest {
            collection: "notes".to_owned(),
            documents_json: vec![String::new(); documents],
        }
        .encode_to_vec()
    }

    fn put_blob(entries: usize) -> Vec<u8> {
        PutBlobRequest {
            data: b"\x1a\x00\x1a\x00".to_vec(), // Two entries, were it not data.
            user_meta: vec![entry("k"); entries],
            ..PutBlobRequest::default()
        }
        .encode_to_vec()
    }

    fn get_blob(entries: usize) -> Vec<u8> {
        GetBlobRequest {
            blob_ref: Some(blob_ref(entries)),
            min_seq: 9,
        }
        .encode_to_vec()
    }

    #[track_caller]
    fn assert_refused(refused: Result<(), Status>, code: Code, name: &str, text: &str) {
        let refused = refused.unwrap_err();
        assert_eq!((refused.code(), refused.message()), (code, text));
        let said = refused.metadata().get("persia-error-code").unwrap();
        assert_eq!(said, name);
    }

    /// SPEC §12.2: each cap admits exactly its number, and the refusal says how many the message holds.
    #[test]
    fn a_message_over_its_cap_is_refused_before_it_is_decoded() {
        admit::<PutRequest>(&put(10_000)).unwrap();
        for over in [10_001, 200_000] {
            assert_refused(
                admit::<PutRequest>(&put(over)),
                Code::ResourceExhausted,
                "PERSIA_LIMIT",
                &format!("a Put message of {over} documents: a message holds at most 10000"),
            );
        }
        admit::<PutBlobRequest>(&put_blob(32)).unwrap();
        admit::<GetBlobRequest>(&get_blob(32)).unwrap();
        for over in [33, 50_000] {
            let text = format!("{over} user_meta entries, at most 32 allowed");
            for refused in [
                admit::<PutBlobRequest>(&put_blob(over)),
                admit::<GetBlobRequest>(&get_blob(over)),
            ] {
                assert_refused(
                    refused,
                    Code::InvalidArgument,
                    "PERSIA_INVALID_ARGUMENT",
                    &text,
                );
            }
        }
    }

    /// A `blob_ref` written twice is one of the entries of both, as the decoder merges them.
    #[test]
    fn a_blob_ref_written_twice_counts_the_entries_of_both() {
        let twice = [get_blob(20), get_blob(20)].concat();
        let decoded = GetBlobRequest::decode(twice.as_slice()).unwrap();
        assert_eq!(decoded.blob_ref.unwrap().user_meta.len(), 40);
        assert_refused(
            admit::<GetBlobRequest>(&twice),
            Code::InvalidArgument,
            "PERSIA_INVALID_ARGUMENT",
            "40 user_meta entries, at most 32 allowed",
        );
    }

    /// The decoder fills its lists up to the fault, so a fault behind the entries does not hide them.
    #[test]
    fn entries_before_a_fault_are_counted() {
        for fault in [&b"\x12\x05ab"[..], b"\x07", b"\xff", b"\x12", b"\x0c"] {
            let broken = [put(10_001).as_slice(), fault].concat();
            PutRequest::decode(broken.as_slice()).unwrap_err();
            assert_eq!(counts::put_documents(&broken), 10_001, "{fault:?}");
            admit::<PutRequest>(&broken).unwrap_err();
        }
    }

    /// A field of the right number and another wire type is no entry: the decoder refuses it and fills nothing.
    #[test]
    fn a_field_of_another_wire_type_is_not_counted() {
        let varints = b"\x10\x00".repeat(10_001);
        assert_eq!(counts::put_documents(&varints), 0);
        admit::<PutRequest>(&varints).unwrap();
        PutRequest::decode(varints.as_slice()).unwrap_err();
    }

    /// Only the three requests are counted: the same bytes as another message pass, a response with a reference too.
    #[test]
    fn no_other_message_is_counted() {
        admit::<GetRequest>(&put(10_001)).unwrap();
        let stored = PutBlobResponse {
            blob_ref: Some(blob_ref(33)),
            manifest_seq: 1,
            ..PutBlobResponse::default()
        };
        admit::<PutBlobResponse>(&stored.encode_to_vec()).unwrap();
    }

    /// Fields the walk must pass over as well as the ones it counts, whole or cut anywhere.
    fn fields() -> impl Strategy<Value = Vec<u8>> {
        let field = (
            1_u32..8,
            0_u32..6,
            proptest::collection::vec(any::<u8>(), 0..12),
        )
            .prop_map(|(tag, wire, bytes)| {
                let mut field = vec![u8::try_from(tag << 3 | wire).unwrap()];
                match wire {
                    0 => field.push(7),
                    1 => field.extend([1; 8]),
                    2 => {
                        field.push(u8::try_from(bytes.len()).unwrap());
                        field.extend(bytes);
                    }
                    5 => field.extend([1; 4]),
                    _ => {}
                }
                field
            });
        (
            proptest::collection::vec(field, 0..12),
            any::<prop::sample::Index>(),
        )
            .prop_map(|(fields, cut)| {
                let mut bytes = fields.concat();
                if cut.index(3) == 0 {
                    bytes.truncate(cut.index(bytes.len() + 1));
                }
                bytes
            })
    }

    /// Whatever the bytes, a message that decodes has as many entries as the walk counted, and one that does not had
    /// filled no more when the decoder stopped, or one in a `blob_ref` (see `counts`).
    #[track_caller]
    fn assert_counts_agree(bytes: &[u8]) {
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
        let whole = put.merge(bytes).is_ok();
        agree(
            counts::put_documents(bytes),
            put.documents_json.len(),
            whole,
            0,
        );
        let mut put = PutBlobRequest::default();
        let whole = put.merge(bytes).is_ok();
        agree(
            counts::put_blob_user_meta(bytes),
            put.user_meta.len(),
            whole,
            0,
        );
        let mut get = GetBlobRequest::default();
        let whole = get.merge(bytes).is_ok();
        let held = get.blob_ref.map_or(0, |blob_ref| blob_ref.user_meta.len());
        agree(counts::get_blob_user_meta(bytes), held, whole, 1);
    }

    /// Found by the fuzz target: the decoder bounds a nested field by the whole message and only then by the field around
    /// it, so an entry that runs past its `blob_ref` is in the list when the message is refused.
    #[test]
    fn an_entry_past_the_end_of_its_blob_ref_is_the_one_not_counted() {
        let bytes = b"\x0a\x02\x2a\x02\x2a\x00\x00\x2a";
        let mut get = GetBlobRequest::default();
        get.merge(&bytes[..]).unwrap_err();
        assert_eq!(get.blob_ref.unwrap().user_meta.len(), 1);
        assert_eq!(counts::get_blob_user_meta(bytes), 0);
        assert_counts_agree(bytes);
    }

    proptest! {
        #![proptest_config(ProptestConfig {
            rng_seed: proptest::test_runner::RngSeed::Fixed(0x1300_3400_0001),
            failure_persistence: None,
            cases: 4_000,
            ..ProptestConfig::default()
        })]

        #[test]
        fn the_counts_are_the_decoders(bytes in fields()) {
            assert_counts_agree(&bytes);
            // As the payload of a `blob_ref` beside another.
            let len = u8::try_from(bytes.len()).unwrap();
            if len < 128 {
                let nested = [&[0x0a, len], bytes.as_slice(), &[0x0a, 2, 0x2a, 0]].concat();
                assert_counts_agree(&nested);
            }
        }
    }
}
