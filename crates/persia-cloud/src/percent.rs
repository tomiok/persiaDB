//! Percent-encoding, for the texts this crate reads itself: a proxy's user information and Azure's encoded blob names.

/// `text` with each `%XX` replaced by its byte; `None` when one is not two hex digits, or the bytes are not UTF-8.
pub(crate) fn decoded(text: &str) -> Option<String> {
    let mut bytes = Vec::with_capacity(text.len());
    let mut rest = text.bytes();
    while let Some(byte) = rest.next() {
        if byte == b'%' {
            let mut hex = || char::from(rest.next()?).to_digit(16);
            let (high, low) = (hex()?, hex()?);
            bytes.push(u8::try_from(high.checked_mul(16)?.checked_add(low)?).ok()?);
        } else {
            bytes.push(byte);
        }
    }
    String::from_utf8(bytes).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percent_sequences_are_bytes_and_the_rest_is_kept() {
        for (text, decoded_text) in [
            ("", Some("")),
            ("a+b é", Some("a+b é")),
            ("%41%7a%7A", Some("Azz")),
            ("%C3%A9", Some("é")),
            ("%25", Some("%")),
            ("%", None),
            ("%4", None),
            ("%zz", None),
            ("%+1", None),
            ("%C3", None),
        ] {
            assert_eq!(decoded(text).as_deref(), decoded_text, "{text}");
        }
    }
}
