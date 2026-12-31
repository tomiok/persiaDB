//! Fuzz the filter of a listing's XML (ROADMAP 12.1.18, 12.1.33; SPEC §10.1.2, Objects): any page is cut or left
//! without a panic, and a page of any names keeps exactly those that are keys, in their order. (A cut page can have more
//! to cut when it was no XML: what is on either side of a cut entry can join into one.)
//!
//! The input is a page as it is, and then the names of one, a line each. The files are compiled by path, so the fuzz
//! workspace does not depend on `persia-cloud` and its HTTP stack.
#![no_main]

use libfuzzer_sys::fuzz_target;
use persia_storage::Key;

#[allow(dead_code)] // Which request is a listing is not this target's.
#[path = "../../crates/persia-cloud/src/listing.rs"]
mod listing;
#[path = "../../crates/persia-cloud/src/percent.rs"]
mod percent;

use listing::without_foreign_names;

/// The elements of a page's entries, in the two forms: around a name, with its last `/` or not.
const ENTRIES: [(&str, &str); 4] = [
    ("<Contents><Size>1</Size><Key>", "</Key></Contents>"),
    ("<CommonPrefixes><Prefix>", "/</Prefix></CommonPrefixes>"),
    ("<Blob><Name>", "</Name><Properties/></Blob>"),
    ("<BlobPrefix><Name>", "/</Name></BlobPrefix>"),
];

/// `name` as Azure writes one with a character XML cannot hold.
fn percent_encoded(name: &str) -> String {
    name.bytes().map(|byte| format!("%{byte:02X}")).collect()
}

/// `name` as XML text, what XML cannot hold as a reference.
fn escaped(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            c if c.is_control() => out.push_str(&format!("&#{};", u32::from(c))),
            c => out.push(c),
        }
    }
    out
}

fuzz_target!(|data: &[u8]| {
    let _ = without_foreign_names(data);
    let Ok(text) = std::str::from_utf8(data) else {
        return;
    };
    let (mut all, mut keys) = (String::from("<L>"), String::from("<L>"));
    for (name, (before, after)) in text.split('\n').zip(ENTRIES.into_iter().cycle()) {
        let entry = format!("{before}{}{after}", escaped(name));
        all.push_str(&entry);
        if Key::new(name).is_ok() {
            keys.push_str(&entry);
        }
    }
    for name in text.split('\n') {
        let encoded = percent_encoded(name);
        all.push_str(&format!(
            "<Blob><Name Encoded=\"true\">{encoded}</Name></Blob>"
        ));
        if Key::new(name).is_ok() {
            // A key has no ASCII control character, and the filter writes the others as they are.
            let written = name
                .replace('&', "&amp;")
                .replace('<', "&lt;")
                .replace('>', "&gt;");
            keys.push_str(&format!("<Blob><Name>{written}</Name></Blob>"));
        }
    }
    all.push_str("</L>");
    keys.push_str("</L>");
    // The encoded names, one at least, are always cut or written anew.
    assert_eq!(without_foreign_names(all.as_bytes()), Some(keys));
});
