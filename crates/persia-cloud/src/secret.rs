//! Secrets in memory (SPEC §10.1.2, Secrets; §17): a credential, a proxy's password, a value of the store's
//! environment. None of them may reach a `Debug`, `Display`, error or `tracing` event of this crate.
//!
//! They are not wiped from memory: the provider's library keeps its own plain copies (SPEC §10.1.2).

use std::fmt;

/// What a secret is replaced by wherever text might have shown it.
pub(crate) const REDACTED: &str = "<redacted>";

/// A secret shorter than this is not scrubbed from text: replacing every `a` or `1` in a message would make it
/// unreadable and protect nothing.
const MIN_SCRUBBED: usize = 4;

/// A secret value. Its `Debug` is `<redacted>` and it has no `Display`, so it reaches text only through
/// [`expose`](Self::expose), which is called where the value is handed to the provider's library.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Secret(String);

impl Secret {
    pub(crate) fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    /// The value, for the provider's library only.
    pub(crate) fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(REDACTED)
    }
}

/// `text` with every occurrence of each secret (of at least 4 bytes) replaced by `<redacted>`, the longest first so a
/// secret that contains another goes whole. For Persia-written text with a part that came from outside (a file's
/// `type`, an endpoint's path), never for a library's text, which is not shown at all (SPEC §10.1.2, Errors).
pub(crate) fn scrub<'a>(text: &str, secrets: impl IntoIterator<Item = &'a str>) -> String {
    let mut secrets: Vec<&str> = secrets
        .into_iter()
        .filter(|secret| secret.len() >= MIN_SCRUBBED)
        .collect();
    secrets.sort_by_key(|secret| std::cmp::Reverse(secret.len()));
    let mut out = text.to_owned();
    for secret in secrets {
        if out.contains(secret) {
            out = out.replace(secret, REDACTED);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_secret_debugs_as_redacted() {
        let secret = Secret::new("FAKE-SECRET-0123456789");
        assert_eq!(format!("{secret:?}"), "<redacted>");
        assert_eq!(format!("{:?}", Some(secret.clone())), "Some(<redacted>)");
        assert_eq!(secret.expose(), "FAKE-SECRET-0123456789");
    }

    #[test]
    fn scrub_replaces_secrets_of_four_bytes_or_more() {
        assert_eq!(
            scrub("type FAKE-TOKEN here", ["FAKE-TOKEN"]),
            "type <redacted> here"
        );
        // Shorter ones are left: they would garble the message and hide nothing.
        assert_eq!(scrub("a b c abc", ["a", "abc"]), "a b c abc");
        assert_eq!(scrub("abcd", ["abcd"]), "<redacted>");
        // The longest first, so a secret containing another is not left half shown.
        assert_eq!(
            scrub("x FAKE-SECRET-LONG y", ["FAKE", "FAKE-SECRET-LONG"]),
            "x <redacted> y"
        );
        assert_eq!(scrub("nothing", std::iter::empty()), "nothing");
    }
}
