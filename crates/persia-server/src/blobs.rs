//! The blob reference of `persia.proto` and the embedded one, in both directions (SPEC §12.2, §9.1; ROADMAP 13.0.7).
//!
//! `BlobRef` is the one typed payload of the protocol (ADR-0079 item 2). Three faults of its wire form are checked
//! here, each an `INVALID_ARGUMENT` the service makes itself: a blob id that is not 64 lowercase hex digits (the
//! id's parse error is not a `persia::Error`), more `user_meta` entries than a blob may have (the embedded API has
//! that rule for a map, and a message's entries are counted before one is built), and a `user_meta` key that
//! appears twice (the embedded map would keep the last one, silently). Every other rule is the embedded API's,
//! through `persia::blob_ref`.

use std::collections::BTreeMap;
use std::collections::btree_map::Entry;

use persia::{BlobId, BlobRef};
use persia_proto::v1 as proto;
use tonic::Status;

use crate::request_id::RequestId;
use crate::status;

/// The blob id that `text` writes: 64 lowercase hex digits (SPEC §9.1), the one form an id has as text. Anything
/// else, the empty text included, is refused; `field` names the request's field in the message.
pub(crate) fn blob_id(field: &str, text: &str) -> Result<BlobId, Status> {
    text.parse()
        .map_err(|defect| status::invalid(&format!("invalid {field}: {defect}")))
}

/// The annotations `entries` list, as the map the embedded API takes (SPEC §9.1), checked in this order (SPEC
/// §12.2). More entries than a blob may have ([`BlobRef::MAX_META_ENTRIES`]) are refused by their count, before any
/// map is built and whatever their keys: a message of the maximum size holds millions of entries, and a map of them
/// was many times the message (ADR-0079 item 10). The text is the format layer's for the same fault. Then a key that
/// appears twice is refused, whatever its two values: a map would keep one of them and say nothing. A repeated key
/// longer than a key may be ([`BlobRef::MAX_META_KEY_LEN`]) is named by its length, not quoted: a status does not
/// carry a peer's megabytes back. The lengths of the keys and of the values are not checked here: they are the
/// embedded API's.
pub(crate) fn user_meta(
    entries: Vec<proto::MetaEntry>,
) -> Result<BTreeMap<String, String>, Status> {
    let count = entries.len();
    if count > BlobRef::MAX_META_ENTRIES {
        let max = BlobRef::MAX_META_ENTRIES;
        let text = format!("{count} user_meta entries, at most {max} allowed");
        return Err(status::invalid(&text));
    }
    let mut map = BTreeMap::new();
    for proto::MetaEntry { key, value } in entries {
        match map.entry(key) {
            Entry::Vacant(free) => {
                free.insert(value);
            }
            Entry::Occupied(taken) => {
                let key = taken.key();
                let text = if key.len() > BlobRef::MAX_META_KEY_LEN {
                    format!("user_meta has a key of {} bytes twice", key.len())
                } else {
                    format!("user_meta has the key {key:?} twice")
                };
                return Err(status::invalid(&text));
            }
        }
    }
    Ok(map)
}

/// The embedded reference a request's `BlobRef` writes, checked in this order (SPEC §12.2): the form of `blob_id`,
/// the count of the `user_meta` entries, a repeated `user_meta` key, then the value rules of SPEC §9.1
/// (`persia::blob_ref`: the chunk size and the chunk count, the `mime`, which is never empty in a reference, and the
/// lengths of the keys and values of `user_meta`), whose refusal is the embedded one. Whether the database holds
/// such a blob is the read's to say.
pub(crate) fn from_proto(given: proto::BlobRef, id: &RequestId) -> Result<BlobRef, Status> {
    let proto::BlobRef {
        blob_id: text,
        size,
        mime,
        chunk_size,
        user_meta: entries,
    } = given;
    let blob_id = blob_id("blob_id", &text)?;
    let user_meta = user_meta(entries)?;
    persia::blob_ref(blob_id, size, mime, chunk_size, user_meta)
        .map_err(|err| status::from_error(err, id))
}

/// `stored` as the protocol writes it: the id as 64 lowercase hex digits, and the annotations in the byte order of
/// their keys, the order the map has and SPEC §9.1 encodes.
pub(crate) fn to_proto(stored: &BlobRef) -> proto::BlobRef {
    proto::BlobRef {
        blob_id: stored.blob_id().to_string(),
        size: stored.size(),
        mime: stored.mime().to_owned(),
        chunk_size: stored.chunk_size(),
        user_meta: stored
            .user_meta()
            .iter()
            .map(|(key, value)| proto::MetaEntry {
                key: key.clone(),
                value: value.clone(),
            })
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)] // Tests: inputs are fixed.

    use tonic::Code;

    use super::*;

    /// The SHA-256 of no bytes: a well-formed id.
    const EMPTY: &str = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";

    fn entry(key: &str, value: &str) -> proto::MetaEntry {
        proto::MetaEntry {
            key: key.to_owned(),
            value: value.to_owned(),
        }
    }

    fn given(user_meta: Vec<proto::MetaEntry>) -> proto::BlobRef {
        proto::BlobRef {
            blob_id: EMPTY.to_owned(),
            size: 10 << 20,
            mime: "image/jpeg".to_owned(),
            chunk_size: 4 << 20,
            user_meta,
        }
    }

    fn error_code(status: &Status) -> Option<&str> {
        status
            .metadata()
            .get(status::ERROR_CODE_KEY)
            .map(|name| name.to_str().unwrap())
    }

    #[track_caller]
    fn assert_invalid(status: &Status, message: &str) {
        assert_eq!(status.code(), Code::InvalidArgument, "{status:?}");
        assert_eq!(error_code(status), Some("PERSIA_INVALID_ARGUMENT"));
        assert_eq!(status.message(), message);
    }

    /// Both directions, field by field: a reference of the protocol reads as the embedded one with the same values,
    /// which writes back as the same message. Five different values, so a field read from another would show.
    #[test]
    fn a_reference_converts_both_ways_field_by_field() {
        let id = RequestId::generate();
        let sent = given(vec![entry("camera", "x100"), entry("iso", "200")]);
        let read = from_proto(sent.clone(), &id).unwrap();
        assert_eq!(read.blob_id().to_string(), EMPTY);
        assert_eq!(read.blob_id(), EMPTY.parse().unwrap());
        assert_eq!((read.size(), read.chunk_size()), (10 << 20, 4 << 20));
        assert_eq!(read.mime(), "image/jpeg");
        let meta: Vec<(&str, &str)> = read
            .user_meta()
            .iter()
            .map(|(key, value)| (key.as_str(), value.as_str()))
            .collect();
        assert_eq!(meta, [("camera", "x100"), ("iso", "200")]);
        assert_eq!(to_proto(&read), sent);

        // The embedded constructor builds the same value: the conversion adds no rule and loses no field.
        let built = persia::blob_ref(
            EMPTY.parse().unwrap(),
            10 << 20,
            "image/jpeg",
            4 << 20,
            read.user_meta().clone(),
        )
        .unwrap();
        assert_eq!(read, built);
    }

    /// A response lists the annotations in the byte order of their keys (SPEC §12.2), whatever order a request
    /// gave them in, and an absent `user_meta` and an empty one are the same value (SPEC §9.1).
    #[test]
    fn annotations_are_written_in_key_byte_order() {
        let id = RequestId::generate();
        let sent = given(vec![entry("b", "2"), entry("B", "3"), entry("a", "1")]);
        let written = to_proto(&from_proto(sent, &id).unwrap());
        assert_eq!(
            written.user_meta,
            [entry("B", "3"), entry("a", "1"), entry("b", "2")]
        );
        assert_eq!(
            to_proto(&from_proto(given(vec![]), &id).unwrap()),
            given(vec![])
        );
    }

    /// The id's one text form (SPEC §9.1): 64 lowercase hex digits. Each other form is the service's own
    /// `INVALID_ARGUMENT`, which names the field.
    #[test]
    fn a_blob_id_is_64_lowercase_hex_digits() {
        assert_eq!(blob_id("blob_id", EMPTY).unwrap().to_string(), EMPTY);
        let all = "f".repeat(64);
        assert_eq!(blob_id("blob_id", &all).unwrap().as_bytes(), &[0xff; 32]);

        let upper = EMPTY.to_uppercase();
        let not_hex = EMPTY.replacen('e', "g", 1);
        let spaced = format!(" {}", EMPTY.get(1..).unwrap());
        // 64 bytes that are not 64 characters: the length is counted in bytes, and no index is ever sliced.
        let wide = format!("é{}", EMPTY.get(2..).unwrap());
        for (text, message) in [
            ("", "blob id must be 64 hex characters, got 0 bytes"),
            (
                EMPTY.get(..63).unwrap(),
                "blob id must be 64 hex characters, got 63 bytes",
            ),
            (
                &format!("{EMPTY}0"),
                "blob id must be 64 hex characters, got 65 bytes",
            ),
            (
                &upper,
                "blob id has a byte that is not a lowercase hex digit at index 0",
            ),
            (
                &not_hex,
                "blob id has a byte that is not a lowercase hex digit at index 0",
            ),
            (
                &spaced,
                "blob id has a byte that is not a lowercase hex digit at index 0",
            ),
            (
                &wide,
                "blob id has a byte that is not a lowercase hex digit at index 0",
            ),
        ] {
            for field in ["blob_id", "expected_blob_id"] {
                let refused = blob_id(field, text).unwrap_err();
                assert_invalid(&refused, &format!("invalid {field}: {message}"));
            }
        }
    }

    /// A key twice is refused whether its values are equal or not, and names the key; the same value under two
    /// keys is not a repeat.
    #[test]
    fn a_repeated_annotation_key_is_refused() {
        for second in ["1", "2"] {
            let entries = vec![entry("k", "1"), entry("other", "x"), entry("k", second)];
            let refused = user_meta(entries).unwrap_err();
            assert_invalid(&refused, r#"user_meta has the key "k" twice"#);
        }
        let map = user_meta(vec![entry("a", "same"), entry("b", "same")]).unwrap();
        assert_eq!(map.len(), 2);
        assert_eq!(user_meta(vec![]).unwrap(), BTreeMap::new());

        // The empty key twice is a repeat too: the repeat is found before the embedded API refuses the key.
        let refused = user_meta(vec![entry("", "1"), entry("", "2")]).unwrap_err();
        assert_invalid(&refused, r#"user_meta has the key "" twice"#);
    }

    /// `count` annotations under keys that differ.
    fn entries(count: usize) -> Vec<proto::MetaEntry> {
        (0..count).map(|n| entry(&format!("k{n}"), "v")).collect()
    }

    /// The count of the entries is the server's own check, the first of the annotations (SPEC §12.2; ADR-0079 item
    /// 10): 32 entries pass, 33 are refused by their count, in the format layer's words for that fault, and the
    /// count answers before a repeated key does.
    #[test]
    fn more_annotations_than_a_blob_may_have_are_refused_by_their_count() {
        const TOO_MANY: &str = "33 user_meta entries, at most 32 allowed";
        let most = user_meta(entries(32)).unwrap();
        assert_eq!(most.len(), 32);
        assert_invalid(&user_meta(entries(33)).unwrap_err(), TOO_MANY);
        let far_more = user_meta(entries(100_000)).unwrap_err();
        assert_invalid(&far_more, "100000 user_meta entries, at most 32 allowed");

        // The words are the embedded API's for a map of 33, which says them behind its own context.
        let map = entries(33).into_iter().map(|e| (e.key, e.value));
        let embedded =
            persia::blob_ref(EMPTY.parse().unwrap(), 1, "a/b", 1, map.collect()).unwrap_err();
        assert_eq!(embedded.code(), persia::ErrorCode::InvalidArgument);
        assert_eq!(
            embedded.message(),
            format!("cannot build the blob reference: invalid blob reference: {TOO_MANY}")
        );

        // 33 entries with a key twice: the count, not the key. A map of them holds 32 keys, so a count taken of
        // the map would let them through to the repeated key, or to the store.
        let mut repeated = entries(32);
        repeated.push(entry("k0", "again"));
        assert_invalid(&user_meta(repeated.clone()).unwrap_err(), TOO_MANY);
        let one_key = vec![entry("k", "v"); 33];
        assert_invalid(&user_meta(one_key).unwrap_err(), TOO_MANY);
        let refused = from_proto(given(repeated), &RequestId::generate()).unwrap_err();
        assert_invalid(&refused, TOO_MANY);
        // 32 entries with a key twice: within the count, so the key.
        let mut repeated = entries(31);
        repeated.push(entry("k0", "again"));
        let refused = user_meta(repeated).unwrap_err();
        assert_invalid(&refused, r#"user_meta has the key "k0" twice"#);
    }

    /// A repeated key longer than a key may be, 128 bytes (SPEC §9.1), is named by its length in bytes and not
    /// quoted: the status does not carry it back. A key of the limit is quoted, as a shorter one is.
    #[test]
    fn a_repeated_key_over_the_longest_is_named_by_its_length() {
        let twice = |key: &str| user_meta(vec![entry(key, "1"), entry(key, "2")]).unwrap_err();
        let longest = "k".repeat(128);
        assert_invalid(
            &twice(&longest),
            &format!("user_meta has the key {longest:?} twice"),
        );
        for len in [129, 1024, 1 << 20] {
            let refused = twice(&"k".repeat(len));
            assert_invalid(
                &refused,
                &format!("user_meta has a key of {len} bytes twice"),
            );
        }
        // Bytes, not characters: 65 characters of two bytes each are over the limit.
        let refused = twice(&"é".repeat(65));
        assert_invalid(&refused, "user_meta has a key of 130 bytes twice");
    }

    /// The order of a reference's checks (SPEC §12.2): the id's form, then the count of the annotations, then a
    /// repeated key, then the embedded value rules, whose refusal is the embedded one, message and all.
    #[test]
    fn a_reference_is_checked_in_the_specs_order() {
        let id = RequestId::generate();
        // Every fault at once: the id's form is reported.
        let mut every = given(vec![entry("k", "1"); 33]);
        every.blob_id = "nope".to_owned();
        every.chunk_size = 0;
        every.mime = String::new();
        let refused = from_proto(every.clone(), &id).unwrap_err();
        assert_invalid(
            &refused,
            "invalid blob_id: blob id must be 64 hex characters, got 4 bytes",
        );

        // A well-formed id: the count of the annotations.
        every.blob_id = EMPTY.to_owned();
        let refused = from_proto(every.clone(), &id).unwrap_err();
        assert_invalid(&refused, "33 user_meta entries, at most 32 allowed");

        // No more of them than a blob may have: the repeated key.
        every.user_meta.truncate(2);
        let refused = from_proto(every, &id).unwrap_err();
        assert_invalid(&refused, r#"user_meta has the key "k" twice"#);

        // No repeat: the embedded rules, one at a time, each with the embedded message.
        let embedded = |size, mime: &str, chunk_size, meta: BTreeMap<String, String>| {
            persia::blob_ref(EMPTY.parse().unwrap(), size, mime, chunk_size, meta).unwrap_err()
        };
        let mut no_chunk = given(vec![]);
        no_chunk.chunk_size = 0;
        let mut no_mime = given(vec![]);
        no_mime.mime = String::new();
        let mut too_long = given(vec![]);
        too_long.size = u64::MAX;
        let cases = [
            (
                no_chunk,
                embedded(10 << 20, "image/jpeg", 0, BTreeMap::new()),
            ),
            (no_mime, embedded(10 << 20, "", 4 << 20, BTreeMap::new())),
            (
                too_long,
                embedded(u64::MAX, "image/jpeg", 4 << 20, BTreeMap::new()),
            ),
            (
                given(vec![entry("", "empty key")]),
                embedded(
                    10 << 20,
                    "image/jpeg",
                    4 << 20,
                    BTreeMap::from([(String::new(), "empty key".to_owned())]),
                ),
            ),
        ];
        for (sent, same) in cases {
            assert_eq!(same.code(), persia::ErrorCode::InvalidArgument, "{same}");
            let refused = from_proto(sent, &id).unwrap_err();
            assert_invalid(&refused, same.message());
        }
    }
}
