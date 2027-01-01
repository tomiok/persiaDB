//! Fuzz the parser of a proxy's text (ROADMAP 12.1.33; SPEC §10.3, Proxy), which comes from the environment: any text is a
//! checked proxy or a refusal, the URL given to the HTTP client never holds the user information, and nothing printed
//! does.
//!
//! The files are compiled by path, so the fuzz workspace does not depend on `persia-cloud` and its HTTP stack.
#![no_main]

use libfuzzer_sys::fuzz_target;

#[allow(dead_code)] // The endpoints' half is not this target's.
#[path = "../../crates/persia-cloud/src/endpoint.rs"]
mod endpoint;
#[path = "../../crates/persia-cloud/src/percent.rs"]
mod percent;
#[allow(dead_code)] // The scrubbing is not this target's.
#[path = "../../crates/persia-cloud/src/secret.rs"]
mod secret;
#[path = "../../crates/persia-cloud/src/proxy/target.rs"]
mod target;

use target::Target;

/// The bytes of padded standard base64.
fn unbase64(text: &str) -> Vec<u8> {
    let mut out = Vec::new();
    let (mut bits, mut held) = (0_u32, 0_u32);
    for byte in text.trim_end_matches('=').bytes() {
        let sextet = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            other => panic!("not base64: {other}"),
        };
        held = (held << 6) | u32::from(sextet);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((held >> bits) as u8);
            held &= (1 << bits) - 1;
        }
    }
    out
}

fuzz_target!(|text: &str| {
    // What a `Debug` shows of an option that may not even parse.
    let _shown = endpoint::redact(text);
    let Ok(target) = Target::parse(text) else {
        return;
    };
    let url = target.url();
    assert!(
        url.starts_with("http://") || url.starts_with("https://"),
        "{url}"
    );
    assert!(!url.contains(['@', '?', '#', ' ']), "{url}");
    // The checked URL is a proxy without user information, and reads as itself.
    let again = Target::parse(url).expect("a checked proxy parses");
    assert_eq!(again.url(), url);
    assert_eq!(again.authorization(), None);

    let user_info = endpoint::user_info(text);
    assert_eq!(target.authorization().is_some(), user_info.is_some());
    let (Some(authorization), Some(user_info)) = (target.authorization(), user_info) else {
        return;
    };
    let sent = unbase64(authorization.strip_prefix("Basic ").expect("Basic"));
    let (user, password) = user_info.split_once(':').unwrap_or((user_info, ""));
    let expected = [user, password].map(|part| percent::decoded(part).expect("it was decoded"));
    assert_eq!(sent, expected.join(":").into_bytes());
    assert!(!format!("{target:?}").contains(authorization));
});
