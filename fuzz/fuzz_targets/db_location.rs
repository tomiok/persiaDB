//! Fuzz the location `Db::open` takes (ROADMAP 10.1.1, 12.1.2; SPEC §8.1, §10.2): arbitrary text never panics; text
//! that is not `scheme://...` is the path itself; a `file://` URL is the only one that yields a path, and every refusal
//! is `InvalidArgument` for an empty text, a malformed `file://` URL or a cloud URL `CloudUrl::parse` refuses, and
//! `Unsupported` for every other scheme. A cloud URL that parses reads back, through its canonical text, as itself, and
//! a refused one is quoted without its query or fragment.
#![no_main]

use libfuzzer_sys::fuzz_target;
use persia::ErrorCode;
use persia_storage::{CloudProvider, CloudUrl};

fuzz_target!(|data: &[u8]| {
    let Ok(text) = std::str::from_utf8(data) else {
        return;
    };
    let scheme = text
        .split_once("://")
        .map(|(scheme, _)| scheme)
        .filter(|scheme| {
            let mut chars = scheme.chars();
            chars.next().is_some_and(|c| c.is_ascii_alphabetic())
                && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
        });
    let url = scheme.is_some();
    let cloud = scheme.is_some_and(|s| CloudProvider::from_scheme(s).is_some());
    let parsed = CloudUrl::parse(text);
    if let Ok(parsed) = &parsed {
        assert!(cloud, "only an s3, gs or az URL parses: {text:?}");
        let shown = parsed.to_string();
        let again = CloudUrl::parse(&shown).expect("a cloud URL's canonical text parses");
        assert_eq!(&again, parsed, "{text:?} -> {shown:?}");
        assert_eq!(
            again.to_string(),
            shown,
            "the canonical text is a fixed point"
        );
        // An oracle of its own for what may be accepted (SPEC §10.2), so over-acceptance fails too: every name is
        // 3 to 222 bytes of lowercase letters, digits, `.`, `-` and `_`, starts and ends with a letter or a digit,
        // and the text the URL came from has no query, fragment or user information before its bucket.
        let names = std::iter::once(parsed.bucket()).chain(parsed.account());
        for name in names {
            assert!((3..=222).contains(&name.len()), "{text:?}: {name:?}");
            assert!(
                name.bytes().all(|b| b.is_ascii_lowercase()
                    || b.is_ascii_digit()
                    || matches!(b, b'.' | b'-' | b'_')),
                "{text:?}: {name:?}"
            );
            assert!(
                name.bytes()
                    .next()
                    .is_some_and(|b| b.is_ascii_alphanumeric())
                    && name
                        .bytes()
                        .last()
                        .is_some_and(|b| b.is_ascii_alphanumeric()),
                "{text:?}: {name:?}"
            );
        }
        assert!(!text.contains(['?', '#']), "{text:?}");
        assert!(!shown.contains(['?', '#', '@']), "{text:?} -> {shown:?}");
    }
    // A refused URL is quoted without anything from its first `?` or `#` (SPEC §10.2): a SAS token is a query.
    if let Err(e) = &parsed {
        assert!(!e.url.contains(['?', '#']), "{text:?} -> {:?}", e.url);
    }
    match persia::internal::location_path(text) {
        Ok(path) => {
            if !url {
                assert_eq!(path.as_os_str(), text, "a path is taken as it is");
            } else {
                assert!(
                    text.get(..7)
                        .is_some_and(|s| s.eq_ignore_ascii_case("file://"))
                );
            }
        }
        Err(e) => {
            assert!(url || text.is_empty(), "a path is never refused: {text:?}");
            let file = text
                .get(..7)
                .is_some_and(|s| s.eq_ignore_ascii_case("file://"));
            // Only malformed input is invalid: an empty text, a file:// URL, a cloud URL its parser refuses; every
            // other scheme is unsupported.
            let expected = if file || text.is_empty() || (cloud && parsed.is_err()) {
                ErrorCode::InvalidArgument
            } else {
                ErrorCode::Unsupported
            };
            assert_eq!(e.code(), expected, "{text:?}");
        }
    }
});
