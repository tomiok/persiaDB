//! Fuzz the location `Db::open` takes (ROADMAP 10.1.1, 12.1.2; SPEC §8.1, §10.2): arbitrary text never panics; text
//! that is not `scheme://...` is the path itself; a `file://` URL is the only one that yields a path, and every refusal
//! is `InvalidArgument` for an empty text, a malformed `file://` URL or a cloud URL `CloudUrl::parse` refuses, and
//! `Unsupported` for every other scheme. A cloud URL that parses reads back, through its canonical text, as itself.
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
