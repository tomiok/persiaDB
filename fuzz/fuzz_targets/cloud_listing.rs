//! Fuzz the filter of a listing's XML (ROADMAP 12.1.18, 12.1.33; SPEC §10.1.2, Objects): any page is cut or left, a cut
//! page has nothing more to cut, and a page of any names keeps exactly those that are keys, in their order.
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
    if let Some(cut) = without_foreign_names(data) {
        assert_eq!(without_foreign_names(cut.as_bytes()), None);
    }
    let Ok(text) = std::str::from_utf8(data) else {
        return;
    };
    let (mut all, mut keys, mut foreign) = (String::from("<L>"), String::from("<L>"), false);
    for (name, (before, after)) in text.split('\n').zip(ENTRIES.into_iter().cycle()) {
        let entry = format!("{before}{}{after}", escaped(name));
        all.push_str(&entry);
        if Key::new(name).is_ok() {
            keys.push_str(&entry);
        } else {
            foreign = true;
        }
    }
    all.push_str("</L>");
    keys.push_str("</L>");
    assert_eq!(
        without_foreign_names(all.as_bytes()),
        foreign.then_some(keys)
    );
});
