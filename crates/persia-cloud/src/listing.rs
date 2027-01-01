//! A listing's response without the names Persia does not list (SPEC §10.1.2, Objects). The provider's library parses
//! every name of a page: one it refuses (an empty or `.` segment, a control character) fails the whole listing, and it
//! drops a leading or a trailing `/`, so a console's folder marker `a/` looks like the object `a`. Such a name is in a
//! shared bucket, never Persia's, and §10.1 skips it: its entry is cut out of the XML before the library sees it.
//!
//! Only whole entries are cut, and only when their name is read and is no key; whatever this module does not
//! recognise it leaves as it is, for the library to parse or refuse.

use std::borrow::Cow;

use persia_storage::Key;

use crate::percent;

/// The elements a listing has one of per name, with the element that holds the name and whether the name is a prefix
/// (it ends with the delimiter): S3's and GCS's `ListObjectsV2`, then Azure's List Blobs. The two never mix.
const ENTRIES: [Entry; 4] = [
    Entry::new("<Contents>", "</Contents>", "Key", false),
    Entry::new("<CommonPrefixes>", "</CommonPrefixes>", "Prefix", true),
    Entry::new("<Blob>", "</Blob>", "Name", false),
    Entry::new("<BlobPrefix>", "</BlobPrefix>", "Name", true),
];

struct Entry {
    open: &'static str,
    close: &'static str,
    name: &'static str,
    prefix: bool,
}

impl Entry {
    const fn new(
        open: &'static str,
        close: &'static str,
        name: &'static str,
        prefix: bool,
    ) -> Self {
        Self {
            open,
            close,
            name,
            prefix,
        }
    }
}

/// Whether a request's query asks for a listing: `list-type=2` (S3 and GCS) or `comp=list` (Azure).
pub(crate) fn is_listing(query: &str) -> bool {
    query
        .split('&')
        .any(|pair| pair == "list-type=2" || pair == "comp=list")
}

/// The page `body` without the entries whose name is no [`Key`]; `None` when there is none to cut (the page as it
/// came), or when the page is not XML text this module reads: not UTF-8, or with a comment or a CDATA section, where a
/// tag's text need not be a tag.
pub(crate) fn without_foreign_names(body: &[u8]) -> Option<String> {
    let text = std::str::from_utf8(body).ok()?;
    if text.contains("<!") {
        return None;
    }
    let mut out = String::new();
    let mut changed = false;
    let mut rest = text;
    // Each turn takes an entry, or a `<` that opens none, off the front of `rest`.
    while let Some(at) = rest.find('<') {
        let (before, tail) = rest.split_at_checked(at)?;
        out.push_str(before);
        let Some(entry) = ENTRIES.iter().find(|entry| tail.starts_with(entry.open)) else {
            out.push('<');
            rest = tail.get(1..)?;
            continue;
        };
        // One that never closes is no page to edit; looking on for each of many would take time in their square.
        let end = tail.find(entry.close)?.checked_add(entry.close.len())?;
        let whole = tail.get(..end)?;
        match judged(entry, whole) {
            Judged::Kept => out.push_str(whole),
            Judged::Renamed(renamed) => {
                out.push_str(&renamed);
                changed = true;
            }
            Judged::Foreign => changed = true,
        }
        rest = tail.get(whole.len()..)?;
    }
    out.push_str(rest);
    changed.then_some(out)
}

/// What becomes of an entry.
enum Judged {
    /// It stays as it came: its name is a key, or this module cannot read it.
    Kept,
    /// It stays, with its name written so that the library reads it right.
    Renamed(String),
    /// It is cut: its name is no key.
    Foreign,
}

fn judged(entry: &Entry, whole: &str) -> Judged {
    let Some(element) = name_element(entry, whole) else {
        return Judged::Kept;
    };
    let Some(text) = unescaped(element.text) else {
        return Judged::Kept;
    };
    // Azure percent-encodes a name with a character XML cannot hold, and says so in an attribute the library ignores.
    let name = match element.attributes.trim() {
        "" | "Encoded=\"false\"" => text,
        "Encoded=\"true\"" => match percent::decoded(&text) {
            Some(name) => Cow::Owned(name),
            None => return Judged::Foreign,
        },
        _ => return Judged::Kept,
    };
    let key = if entry.prefix {
        // Up to the delimiter, which a common prefix ends with.
        name.strip_suffix('/').unwrap_or(&name)
    } else {
        &name
    };
    if Key::new(key).is_err() {
        return Judged::Foreign;
    }
    if element.attributes.trim() == "Encoded=\"true\"" {
        return Judged::Renamed(format!(
            "{}<{}>{}</{}>{}",
            element.before,
            entry.name,
            escaped(&name),
            entry.name,
            element.after
        ));
    }
    Judged::Kept
}

/// The one element of an entry that holds its name: what is before it, its attributes, its text as written, and what
/// is after it.
struct NameElement<'a> {
    before: &'a str,
    attributes: &'a str,
    text: &'a str,
    after: &'a str,
}

fn name_element<'a>(entry: &Entry, whole: &'a str) -> Option<NameElement<'a>> {
    let mut from = 0_usize;
    loop {
        let at = from.checked_add(whole.get(from..)?.find('<')?)?;
        let inside = at.checked_add(1)?;
        let (tag, _) = whole.get(inside..)?.split_once('>')?;
        let after_tag = inside.checked_add(tag.len())?.checked_add(1)?;
        let Some(attributes) = tag
            .strip_prefix(entry.name)
            .filter(|rest| rest.is_empty() || rest.starts_with([' ', '\t', '\r', '\n', '/']))
        else {
            from = after_tag;
            continue;
        };
        let rest = whole.get(after_tag..)?;
        let (attributes, text, after) = if let Some(attributes) = attributes.strip_suffix('/') {
            // `<Key/>`: the empty name.
            (attributes, "", rest)
        } else {
            let (text, _) = rest.split_once('<')?;
            // The element has text only: anything else in it is not a listing's.
            let after = rest
                .get(text.len()..)?
                .strip_prefix("</")?
                .strip_prefix(entry.name)?
                .strip_prefix('>')?;
            (attributes, text, after)
        };
        // A second name: which of the two the library takes is not this module's to say.
        if after.contains(&format!("<{}", entry.name)) {
            return None;
        }
        return Some(NameElement {
            before: whole.get(..at)?,
            attributes,
            text,
            after,
        });
    }
}

/// `text` with XML's five named references and the numeric ones replaced by their characters; `None` for a reference
/// that is none of them.
fn unescaped(text: &str) -> Option<Cow<'_, str>> {
    if !text.contains('&') {
        return Some(Cow::Borrowed(text));
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some((before, tail)) = rest.split_once('&') {
        out.push_str(before);
        let (reference, after) = tail.split_once(';')?;
        out.push(match reference {
            "amp" => '&',
            "lt" => '<',
            "gt" => '>',
            "quot" => '"',
            "apos" => '\'',
            numeric => {
                let digits = numeric.strip_prefix('#')?;
                let code = match digits.strip_prefix(['x', 'X']) {
                    Some(hex) => u32::from_str_radix(hex, 16),
                    None => digits.parse(),
                };
                char::from_u32(code.ok()?)?
            }
        });
        rest = after;
    }
    out.push_str(rest);
    Some(Cow::Owned(out))
}

/// `text` as an element's text.
fn escaped(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn s3(names: &[&str], prefixes: &[&str]) -> String {
        use std::fmt::Write as _;
        let mut xml = String::from(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<ListBucketResult><Prefix>a//</Prefix><KeyCount>1</KeyCount>",
        );
        for name in names {
            write!(xml, "<Contents><Key>{name}</Key><Size>1</Size></Contents>").unwrap();
        }
        for prefix in prefixes {
            write!(
                xml,
                "<CommonPrefixes><Prefix>{prefix}</Prefix></CommonPrefixes>"
            )
            .unwrap();
        }
        xml.push_str("</ListBucketResult>");
        xml
    }

    fn azure(name_elements: &[&str]) -> String {
        let blobs = name_elements
            .iter()
            .map(|name| format!("\n<Blob>\n  {name}\n  <Properties/></Blob>"))
            .collect::<Vec<_>>()
            .concat();
        format!(
            "<EnumerationResults><Prefix/><Blobs>{blobs}</Blobs><NextMarker/></EnumerationResults>"
        )
    }

    #[test]
    fn a_page_of_keys_is_left_as_it_came() {
        for page in [
            s3(&[], &[]),
            s3(
                &["a", "a/b c", "x&amp;y", "\u{fffe}", "é+%20", "&#x41;"],
                &["a/", "a/b/"],
            ),
            azure(&["<Name>a/b</Name>", "<Name Encoded=\"false\">c</Name>"]),
            String::new(),
            "Not XML < at all".to_owned(),
        ] {
            assert_eq!(without_foreign_names(page.as_bytes()), None, "{page}");
        }
    }

    #[test]
    fn a_foreign_name_is_cut_and_nothing_else() {
        for foreign in [
            "folder/",
            "/lead",
            "/",
            "a//b",
            "a/./b",
            "a/../b",
            ".",
            "..",
            "",
            "ctl&#x1;",
            "ctl&#1;",
            "del\u{7f}",
            "nl&#10;x",
            "tab\tx",
            "back\\slash",
            "c:olon",
        ] {
            let page = s3(&["before", foreign, "after"], &["p/"]);
            assert_eq!(
                without_foreign_names(page.as_bytes()),
                Some(s3(&["before", "after"], &["p/"])),
                "{foreign:?}"
            );
            let page = azure(&["<Name>before</Name>", &format!("<Name>{foreign}</Name>")]);
            assert_eq!(
                without_foreign_names(page.as_bytes()),
                Some(
                    azure(&["<Name>before</Name>"]).replace("</Blob></Blobs>", "</Blob>\n</Blobs>")
                ),
                "{foreign:?}"
            );
        }
        for foreign in ["/", "a//", "./", "a/../", "a/&#x1f;/"] {
            let page = s3(&["k"], &["p/", foreign, "q/"]);
            assert_eq!(
                without_foreign_names(page.as_bytes()),
                Some(s3(&["k"], &["p/", "q/"])),
                "{foreign:?}"
            );
        }
        // The name is the element `Key`, not one whose name only starts so.
        let other = s3(&["a//"], &[]).replace("<Key>", "<KeyMarker>k</KeyMarker><Key>");
        assert_eq!(without_foreign_names(other.as_bytes()), Some(s3(&[], &[])));
        let empty = s3(&["k"], &["p/"])
            .replace("<Key>k</Key>", "<Key/>")
            .replace("<Prefix>p/</Prefix>", "<Prefix />");
        assert_eq!(without_foreign_names(empty.as_bytes()), Some(s3(&[], &[])));
        let page = "<Blobs><BlobPrefix><Name>a//</Name></BlobPrefix><BlobPrefix><Name>b/</Name></BlobPrefix></Blobs>";
        assert_eq!(
            without_foreign_names(page.as_bytes()).as_deref(),
            Some("<Blobs><BlobPrefix><Name>b/</Name></BlobPrefix></Blobs>")
        );
    }

    #[test]
    fn an_encoded_azure_name_is_decoded_or_cut() {
        // Percent-encoded because XML cannot hold it: U+FFFE is a character of a key, U+0001 is not.
        let page = azure(&["<Name Encoded=\"true\">a%3Cb%26%EF%BF%BE</Name>"]);
        assert_eq!(
            without_foreign_names(page.as_bytes()),
            Some(azure(&["<Name>a&lt;b&amp;\u{fffe}</Name>"]))
        );
        for foreign in ["a%01", "a%2F", "a%zz", "a%", "a%FF"] {
            let page = azure(&[&format!("<Name Encoded=\"true\">{foreign}</Name>")]);
            assert_eq!(
                without_foreign_names(page.as_bytes()),
                Some("<EnumerationResults><Prefix/><Blobs>\n</Blobs><NextMarker/></EnumerationResults>".to_owned()),
                "{foreign}"
            );
        }
    }

    #[test]
    fn what_it_does_not_recognise_it_leaves() {
        for page in [
            // A name it cannot read: the library refuses the page, as before.
            s3(&["a//&unknown;"], &[]),
            s3(&["a//&#xD800;"], &[]),
            s3(&["a//&amp"], &[]),
            // Not a listing's shape.
            "<Contents><Key>a//</Key>".to_owned(),
            format!("{}<Contents>", s3(&["a//"], &[])),
            "<Contents><Key>a//<b/></Key></Contents>".to_owned(),
            "<Contents><KeyOther>a//</KeyOther></Contents>".to_owned(),
            "<Contents><Size>1</Size></Contents>".to_owned(),
            "<Blob><Name Other=\"x\">a//</Name></Blob>".to_owned(),
            // Where a tag's text need not be a tag.
            format!("<!-- c -->{}", s3(&["a//"], &[])),
            s3(&["<![CDATA[a//]]>"], &[]),
        ] {
            assert_eq!(without_foreign_names(page.as_bytes()), None, "{page}");
        }
        let mut page = s3(&["a//"], &[]).into_bytes();
        page.push(0xff);
        assert_eq!(without_foreign_names(&page), None, "not UTF-8");
    }

    #[test]
    fn many_entries_that_never_close_take_no_time() {
        let page = "<Contents>".repeat(200_000);
        let started = std::time::Instant::now();
        assert_eq!(without_foreign_names(page.as_bytes()), None);
        assert!(started.elapsed() < std::time::Duration::from_secs(5));
    }

    #[test]
    fn only_a_listing_is_one() {
        for query in [
            "list-type=2&prefix=a",
            "delimiter=%2F&list-type=2",
            "restype=container&comp=list",
        ] {
            assert!(is_listing(query), "{query}");
        }
        for query in [
            "",
            "prefix=list-type=2x",
            "list-type=1",
            "comp=batch",
            "x-comp=list",
            "uploads",
        ] {
            assert!(!is_listing(query), "{query}");
        }
    }

    #[test]
    fn an_entry_with_two_names_is_left_as_it_is() {
        // Judged by the first alone, the second, which is a key, would vanish without an error.
        for entry in [
            "<CommonPrefixes><Prefix>a//</Prefix><Prefix>b/</Prefix></CommonPrefixes>",
            "<Contents><Key>/</Key><Size>1</Size><Key>b</Key></Contents>",
            "<Blob><Name>/</Name><Name Encoded=\"true\">b</Name></Blob>",
            "<Contents><Key/><Key>b</Key></Contents>",
        ] {
            assert_eq!(without_foreign_names(entry.as_bytes()), None, "{entry}");
        }
    }

    /// `name` as a provider writes it: what XML text cannot hold is a reference.
    fn written(name: &str) -> String {
        name.chars()
            .map(|c| match c {
                '&' => "&amp;".to_owned(),
                '<' => "&lt;".to_owned(),
                '>' => "&gt;".to_owned(),
                c if c.is_control() => format!("&#x{:x};", u32::from(c)),
                c => c.to_string(),
            })
            .collect()
    }

    proptest! {
        // A page holds exactly its keys afterwards, in their order, whatever the names are.
        #[test]
        fn a_page_keeps_exactly_its_keys(
            names in prop::collection::vec("[a-c/.&<\u{1}\\\\: é%]{0,6}", 0..8),
        ) {
            let written: Vec<String> = names.iter().map(|name| written(name)).collect();
            let all: Vec<&str> = written.iter().map(String::as_str).collect();
            let keys: Vec<&str> = names
                .iter()
                .zip(&written)
                .filter(|(name, _)| Key::new(name.as_str()).is_ok())
                .map(|(_, written)| written.as_str())
                .collect();
            let page = s3(&all, &[]);
            let expected = (keys.len() != all.len()).then(|| s3(&keys, &[]));
            prop_assert_eq!(without_foreign_names(page.as_bytes()), expected);
        }

        #[test]
        fn no_bytes_panic_and_a_cut_page_has_nothing_more_to_cut(
            parts in prop::collection::vec(
                prop_oneof![
                    Just("<Contents>"), Just("</Contents>"), Just("<Key>"), Just("</Key>"), Just("<Blob>"),
                    Just("</Blob>"), Just("<Name>"), Just("<Name Encoded=\"true\">"), Just("</Name>"), Just("a"),
                    Just("/"), Just("%2"), Just("&#1;"), Just("&"), Just(";"), Just("<"), Just(">"), Just("é"),
                ],
                0..24,
            ),
        ) {
            let page = parts.concat();
            if let Some(cut) = without_foreign_names(page.as_bytes()) {
                prop_assert_eq!(without_foreign_names(cut.as_bytes()), None);
            }
        }
    }
}
