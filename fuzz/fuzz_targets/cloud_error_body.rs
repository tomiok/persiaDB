//! Fuzz the reader of a provider's error code (ROADMAP 12.1.6, 12.1.33; SPEC §10.1.2, Errors): whatever a response body
//! holds, only a code of Persia's list comes out, and only from the body's first `<Code>` element.
//!
//! The file is compiled by path, so the fuzz workspace does not depend on `persia-cloud` and its HTTP stack.
#![no_main]

use libfuzzer_sys::fuzz_target;

#[path = "../../crates/persia-cloud/src/error_body.rs"]
mod error_body;

use error_body::{KNOWN, Missing, code, missing, names_an_unknown_code};

fuzz_target!(|text: &str| {
    if let Some(found) = code(text) {
        assert!(KNOWN.contains(&found));
        assert!(!names_an_unknown_code(text));
        let before = &text[..text.find("<Code>").expect("an element")];
        assert!(text[before.len()..].contains(found));
        // What it says is missing is nothing a caller could take for the object when it is the bucket.
        assert_eq!(
            missing(found) == Missing::Bucket,
            found == "NoSuchBucket" || found == "ContainerNotFound"
        );
    }
    // The same text as the element's.
    if !text.contains('<') {
        let known = KNOWN.iter().copied().find(|known| *known == text.trim());
        assert_eq!(
            code(&format!("<Error><Code>{text}</Code><Message/></Error>")),
            known
        );
        assert_eq!(
            names_an_unknown_code(&format!("<Error><Code>{text}</Code></Error>")),
            known.is_none() && !text.trim().is_empty()
        );
    }
});
