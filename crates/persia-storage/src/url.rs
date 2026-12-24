//! Cloud storage URLs: `s3://bucket/prefix`, `gs://bucket/prefix`, `az://account/container/prefix` (SPEC §10.2;
//! ROADMAP 12.1.2).
//!
//! Parsing is pure: no network, no environment, no credentials (those are SPEC §10.3's, given as options). A URL
//! that parses names exactly one bucket (or Azure account and container) and one key prefix, the root of the remote
//! layout (SPEC §10.4). Nothing is guessed: a name the provider's naming rules refuse, a query, a fragment, a port or
//! a user is refused here, before any request, with the rule it breaks. The parser is written by hand (no URL crate,
//! SPEC §10.2) and never panics.

use core::fmt;
use core::fmt::Write as _;
use core::str::FromStr;

use crate::{Key, KeyDefect};

/// The object store a [`CloudUrl`] names, by its scheme (SPEC §10.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[non_exhaustive]
pub enum CloudProvider {
    /// Amazon S3 and S3-compatible stores (MinIO): `s3://bucket/prefix`.
    S3,
    /// Google Cloud Storage: `gs://bucket/prefix`.
    Gcs,
    /// Azure Blob Storage: `az://account/container/prefix`.
    Azure,
}

impl CloudProvider {
    /// Every provider, in scheme order.
    pub const ALL: [Self; 3] = [Self::S3, Self::Gcs, Self::Azure];

    /// The scheme, lowercase and without `://`: `s3`, `gs` or `az`.
    pub fn scheme(self) -> &'static str {
        match self {
            Self::S3 => "s3",
            Self::Gcs => "gs",
            Self::Azure => "az",
        }
    }

    /// The provider whose scheme is `scheme` (without `://`), compared without case as RFC 3986 says.
    ///
    /// ```
    /// use persia_storage::CloudProvider;
    ///
    /// assert_eq!(CloudProvider::from_scheme("S3"), Some(CloudProvider::S3));
    /// assert_eq!(CloudProvider::from_scheme("file"), None);
    /// ```
    pub fn from_scheme(scheme: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|p| p.scheme().eq_ignore_ascii_case(scheme))
    }
}

impl fmt::Display for CloudProvider {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::S3 => "S3",
            Self::Gcs => "GCS",
            Self::Azure => "Azure Blob Storage",
        })
    }
}

/// A parsed cloud storage URL: the provider, its bucket (an Azure account and container) and the key prefix under
/// which a database's objects live (SPEC §10.2, §10.4).
///
/// ```
/// use persia_storage::{CloudProvider, CloudUrl};
///
/// let url: CloudUrl = "s3://my-bucket/apps/search".parse()?;
/// assert_eq!(url.provider(), CloudProvider::S3);
/// assert_eq!(url.bucket(), "my-bucket");
/// assert_eq!(url.prefix().map(|p| p.as_str()), Some("apps/search"));
///
/// let url = CloudUrl::parse("az://myaccount/mycontainer")?;
/// assert_eq!(url.account(), Some("myaccount"));
/// assert_eq!(url.bucket(), "mycontainer");
/// assert_eq!(url.prefix(), None);
///
/// assert!(CloudUrl::parse("s3://My_Bucket/x").is_err()); // not an S3 bucket name
/// # Ok::<(), persia_storage::InvalidUrl>(())
/// ```
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct CloudUrl {
    provider: CloudProvider,
    account: Option<String>,
    bucket: String,
    prefix: Option<Key>,
}

impl CloudUrl {
    /// Parses `text`: a scheme of [`CloudProvider`] (any case), `://`, the bucket (for `az`, the account, `/` and the
    /// container), then optionally `/` and the percent-encoded key prefix.
    ///
    /// The prefix is percent-decoded once (`%XX` is the byte it names; the result must be UTF-8), may end with one
    /// `/`, which is dropped, and must then be empty or a valid [`Key`] (SPEC §10.1): no empty, `.` or `..` segment,
    /// no control character, `\` or `:`, at most [`Key::MAX_LEN`] bytes. `?` and `#` are refused anywhere (write them
    /// as `%3F` and `%23`), since a query or a fragment would be dropped silently.
    ///
    /// # Errors
    /// [`InvalidUrl`] naming the first rule `text` breaks.
    pub fn parse(text: &str) -> Result<Self, InvalidUrl> {
        parse(text).map_err(|defect| InvalidUrl {
            url: redact(text),
            // A name cut from a URL with user information can hold part of it (`s3://key:pass/word@bucket` makes
            // `key:pass` the bucket), so it is not quoted.
            defect: match defect {
                UrlDefect::Name { what, rule, .. } if has_user_info(text) => UrlDefect::Name {
                    what,
                    name: "<redacted>".to_owned(),
                    rule,
                },
                other => other,
            },
        })
    }

    /// The provider the scheme names.
    pub fn provider(&self) -> CloudProvider {
        self.provider
    }

    /// The Azure storage account; `None` for the other providers.
    pub fn account(&self) -> Option<&str> {
        self.account.as_deref()
    }

    /// The bucket (S3, GCS) or the container (Azure).
    pub fn bucket(&self) -> &str {
        &self.bucket
    }

    /// The key prefix the database's objects live under, without a trailing `/`; `None` for the bucket's root.
    pub fn prefix(&self) -> Option<&Key> {
        self.prefix.as_ref()
    }
}

/// The canonical text: the scheme in lowercase, the names, and the prefix with every byte but ASCII letters, digits,
/// `-`, `.`, `_`, `~` and `/` percent-encoded (uppercase hex). It parses back to an equal `CloudUrl`.
impl fmt::Display for CloudUrl {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}://", self.provider.scheme())?;
        if let Some(account) = &self.account {
            write!(f, "{account}/")?;
        }
        f.write_str(&self.bucket)?;
        if let Some(prefix) = &self.prefix {
            f.write_char('/')?;
            for &byte in prefix.as_str().as_bytes() {
                if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~' | b'/')
                {
                    f.write_char(char::from(byte))?;
                } else {
                    write!(f, "%{byte:02X}")?;
                }
            }
        }
        Ok(())
    }
}

impl fmt::Debug for CloudUrl {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "CloudUrl({self})")
    }
}

impl FromStr for CloudUrl {
    type Err = InvalidUrl;

    fn from_str(s: &str) -> Result<Self, InvalidUrl> {
        Self::parse(s)
    }
}

/// A string rejected as a [`CloudUrl`].
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
// `{url:?}`: the text may hold control characters, which must not reach a terminal or log raw.
#[error("invalid cloud URL {url:?}: {defect}")]
pub struct InvalidUrl {
    /// The rejected text.
    pub url: String,
    /// The first rule it breaks.
    pub defect: UrlDefect,
}

/// Why a string is not a valid [`CloudUrl`].
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum UrlDefect {
    /// The text does not start with `s3://`, `gs://` or `az://` (in any case).
    #[error("not an s3://, gs:// or az:// URL")]
    Scheme,
    /// A `?` or a `#`: a query or a fragment, which would be dropped silently.
    #[error("a query or a fragment ('?' or '#'): write them as %3F and %23 in the prefix")]
    QueryOrFragment,
    /// An `az://` URL with no container after the account.
    #[error("an az:// URL names an account and a container: az://account/container/prefix")]
    MissingContainer,
    /// The bucket, account or container breaks the provider's naming rules (SPEC §10.2).
    #[error("{what} {name:?} is not valid: {rule}")]
    Name {
        /// What the name is: `the S3 bucket`, `the GCS bucket`, `the Azure account` or `the Azure container`.
        what: &'static str,
        /// The rejected name.
        name: String,
        /// The rule it breaks.
        rule: &'static str,
    },
    /// A `%` not followed by two hex digits.
    #[error("a % that is not followed by two hex digits")]
    Percent,
    /// The prefix is not UTF-8 once percent-decoded.
    #[error("the prefix is not UTF-8 once decoded")]
    NotUtf8,
    /// The decoded prefix, without its trailing `/`, is not a valid [`Key`].
    #[error("the prefix is not a valid key: {0}")]
    Prefix(KeyDefect),
}

fn parse(text: &str) -> Result<CloudUrl, UrlDefect> {
    let (scheme, rest) = text.split_once("://").ok_or(UrlDefect::Scheme)?;
    let provider = CloudProvider::from_scheme(scheme).ok_or(UrlDefect::Scheme)?;
    if rest.contains(['?', '#']) {
        return Err(UrlDefect::QueryOrFragment);
    }
    let (first, after) = split_first(rest);
    let (account, bucket, encoded) = match provider {
        CloudProvider::S3 => {
            check_name(first, "the S3 bucket", s3_bucket)?;
            (None, first, after)
        }
        CloudProvider::Gcs => {
            check_name(first, "the GCS bucket", gcs_bucket)?;
            (None, first, after)
        }
        CloudProvider::Azure => {
            check_name(first, "the Azure account", azure_account)?;
            let Some(after) = after else {
                return Err(UrlDefect::MissingContainer);
            };
            let (container, after) = split_first(after);
            if container.is_empty() {
                return Err(UrlDefect::MissingContainer);
            }
            check_name(container, "the Azure container", azure_container)?;
            (Some(first.to_owned()), container, after)
        }
    };
    Ok(CloudUrl {
        provider,
        account,
        bucket: bucket.to_owned(),
        prefix: encoded.map(prefix).transpose()?.flatten(),
    })
}

/// `text` split at its first `/`: what precedes it, and what follows it (`None` without a `/`).
fn split_first(text: &str) -> (&str, Option<&str>) {
    match text.split_once('/') {
        Some((head, tail)) => (head, Some(tail)),
        None => (text, None),
    }
}

fn check_name(
    name: &str,
    what: &'static str,
    rule: fn(&str) -> Result<(), &'static str>,
) -> Result<(), UrlDefect> {
    rule(name).map_err(|rule| UrlDefect::Name {
        what,
        name: redact_user_info(name).into_owned(),
        rule,
    })
}

/// `text` as a refused URL is quoted (SPEC §10.2): its user information replaced by `<redacted>`, taken as everything
/// before its last `@` anywhere (the whole text is the authority's place when it has no `://`), then everything from
/// the first `?` or `#` after that `@` replaced too. Not the last `@` before the first `/`, `?` or `#`: a password can
/// hold any of them (an AWS secret key often holds a `/`). A prefix or a query with an `@` is redacted with it, an
/// over-redaction of a refused URL, never a leak. So a refused `s3://key:secret@bucket` or a SAS query never carries
/// its secret into an error message, or a log.
fn redact(text: &str) -> String {
    // A scheme only when it is one (RFC 3986: a letter, then letters, digits, `+`, `-`, `.`): a `://` in a password
    // is no scheme's, and is not shown as one.
    let is_scheme = |scheme: &str| {
        scheme.starts_with(|c: char| c.is_ascii_alphabetic())
            && scheme
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
    };
    let (scheme, rest) = match text.split_once("://") {
        Some((scheme, rest)) if is_scheme(scheme) => (format!("{scheme}://"), rest),
        _ => (String::new(), text),
    };
    let user_info = redact_user_info(rest);
    let mut shown = scheme;
    match user_info.find(['?', '#']) {
        Some(cut) => {
            shown.push_str(user_info.get(..cut).unwrap_or_default());
            shown.push_str("<redacted>");
        }
        None => shown.push_str(&user_info),
    }
    shown
}

/// Whether `text` has user information as [`redact`] finds it: an `@` anywhere.
fn has_user_info(text: &str) -> bool {
    text.contains('@')
}

/// `authority` with what precedes its last `@` replaced by `<redacted>`.
fn redact_user_info(authority: &str) -> std::borrow::Cow<'_, str> {
    match authority.rfind('@') {
        Some(at) => format!("<redacted>{}", authority.get(at..).unwrap_or("@")).into(),
        None => authority.into(),
    }
}

/// The decoded prefix, `None` when empty. One trailing `/` is dropped: `s3://b/db/` and `s3://b/db` name one root.
fn prefix(encoded: &str) -> Result<Option<Key>, UrlDefect> {
    let decoded = String::from_utf8(percent_decode(encoded)?).map_err(|_| UrlDefect::NotUtf8)?;
    let trimmed = decoded.strip_suffix('/').unwrap_or(&decoded);
    if trimmed.is_empty() {
        return if decoded.is_empty() {
            Ok(None)
        } else {
            // `s3://b//`: a prefix of one empty segment, not the root.
            Err(UrlDefect::Prefix(KeyDefect::EmptySegment))
        };
    }
    Key::new(trimmed)
        .map(Some)
        .map_err(|e| UrlDefect::Prefix(e.defect))
}

/// `encoded` with every `%XX` replaced by the byte it names.
fn percent_decode(encoded: &str) -> Result<Vec<u8>, UrlDefect> {
    let mut bytes = Vec::with_capacity(encoded.len());
    let mut rest = encoded.bytes();
    while let Some(byte) = rest.next() {
        if byte != b'%' {
            bytes.push(byte);
            continue;
        }
        let high = rest.next().and_then(hex_digit);
        let low = rest.next().and_then(hex_digit);
        let byte = high
            .zip(low)
            .and_then(|(high, low)| high.checked_mul(16)?.checked_add(low))
            .ok_or(UrlDefect::Percent)?;
        bytes.push(byte);
    }
    Ok(bytes)
}

fn hex_digit(byte: u8) -> Option<u8> {
    char::from(byte)
        .to_digit(16)
        .and_then(|digit| u8::try_from(digit).ok())
}

fn starts_and_ends_alnum(name: &str) -> bool {
    let alnum = |b: Option<&u8>| b.is_some_and(|b| b.is_ascii_lowercase() || b.is_ascii_digit());
    alnum(name.as_bytes().first()) && alnum(name.as_bytes().last())
}

/// Four dot-separated decimal numbers, as `192.168.5.4`: both S3 and GCS refuse a bucket named like an IPv4 address.
fn ipv4_shaped(name: &str) -> bool {
    let parts: Vec<&str> = name.split('.').collect();
    parts.len() == 4
        && parts
            .iter()
            .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
}

/// S3's general purpose bucket rules: 3–63 characters of lowercase letters, digits, `.` and `-`, starting and ending
/// with a letter or a digit, no `..`, not an IPv4 address. Reserved prefixes and suffixes are left to S3: some name
/// buckets that exist (directory buckets end in `--x-s3`, access point aliases in `-s3alias`).
fn s3_bucket(name: &str) -> Result<(), &'static str> {
    if !(3..=63).contains(&name.len()) {
        return Err("an S3 bucket name is 3 to 63 characters");
    }
    if !name
        .bytes()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'.' | b'-'))
    {
        return Err("an S3 bucket name holds only lowercase letters, digits, '.' and '-'");
    }
    if !starts_and_ends_alnum(name) {
        return Err("an S3 bucket name starts and ends with a letter or a digit");
    }
    if name.contains("..") {
        return Err("an S3 bucket name has no two adjacent periods");
    }
    if ipv4_shaped(name) {
        return Err("an S3 bucket name is not an IP address");
    }
    Ok(())
}

/// GCS's bucket rules: lowercase letters, digits, `-`, `_` and `.`, starting and ending with a letter or a digit;
/// 3–63 characters, or up to 222 when it holds a `.`, with every dot-separated part at most 63 and none empty; not an
/// IPv4 address. Names GCS reserves (`goog` prefixes, `google`) are left to GCS.
fn gcs_bucket(name: &str) -> Result<(), &'static str> {
    // An undotted name is one part, so the part rule below holds it to 63.
    if !(3..=222).contains(&name.len()) {
        return Err("a GCS bucket name is 3 to 63 characters, or up to 222 with dots");
    }
    if !name
        .bytes()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'.' | b'-' | b'_'))
    {
        return Err("a GCS bucket name holds only lowercase letters, digits, '-', '_' and '.'");
    }
    if !starts_and_ends_alnum(name) {
        return Err("a GCS bucket name starts and ends with a letter or a digit");
    }
    if name
        .split('.')
        .any(|part| part.is_empty() || part.len() > 63)
    {
        return Err(
            "a GCS bucket name is at most 63 characters without dots, and each dot-separated part 1 to 63",
        );
    }
    if ipv4_shaped(name) {
        return Err("a GCS bucket name is not an IP address");
    }
    Ok(())
}

/// Azure's storage account rule: 3–24 lowercase letters and digits.
fn azure_account(name: &str) -> Result<(), &'static str> {
    if !(3..=24).contains(&name.len())
        || !name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
    {
        return Err("an Azure storage account name is 3 to 24 lowercase letters and digits");
    }
    Ok(())
}

/// Azure's container rules: 3–63 lowercase letters, digits and `-`, starting and ending with a letter or a digit, no
/// `--`. The special containers (`$root`, `$web`) are not database roots.
fn azure_container(name: &str) -> Result<(), &'static str> {
    if !(3..=63).contains(&name.len()) {
        return Err("an Azure container name is 3 to 63 characters");
    }
    if !name
        .bytes()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    {
        return Err("an Azure container name holds only lowercase letters, digits and '-'");
    }
    if !starts_and_ends_alnum(name) || name.contains("--") {
        return Err(
            "an Azure container name starts and ends with a letter or a digit and has no '--'",
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn url(text: &str) -> CloudUrl {
        CloudUrl::parse(text).unwrap_or_else(|e| panic!("{e}"))
    }

    fn defect(text: &str) -> UrlDefect {
        CloudUrl::parse(text).unwrap_err().defect
    }

    fn prefix_of(text: &str) -> Option<String> {
        url(text).prefix().map(|k| k.as_str().to_owned())
    }

    #[test]
    fn the_three_forms_parse() {
        let s3 = url("s3://my-bucket/apps/search");
        assert_eq!(
            (s3.provider(), s3.account(), s3.bucket()),
            (CloudProvider::S3, None, "my-bucket")
        );
        assert_eq!(
            prefix_of("s3://my-bucket/apps/search").as_deref(),
            Some("apps/search")
        );

        let gs = url("gs://my_bucket.example.com/db");
        assert_eq!(
            (gs.provider(), gs.account(), gs.bucket()),
            (CloudProvider::Gcs, None, "my_bucket.example.com")
        );
        assert_eq!(gs.prefix().map(Key::as_str), Some("db"));

        let az = url("az://account1/container-1/a/b");
        assert_eq!(
            (az.provider(), az.account(), az.bucket()),
            (CloudProvider::Azure, Some("account1"), "container-1")
        );
        assert_eq!(az.prefix().map(Key::as_str), Some("a/b"));
    }

    #[test]
    fn the_root_of_a_bucket_has_no_prefix() {
        for text in [
            "s3://bucket",
            "s3://bucket/",
            "gs://bucket/",
            "az://acct/cont",
            "az://acct/cont/",
        ] {
            assert_eq!(url(text).prefix(), None, "{text}");
        }
    }

    #[test]
    fn one_trailing_slash_is_dropped() {
        assert_eq!(url("s3://bucket/db/"), url("s3://bucket/db"));
        assert_eq!(
            defect("s3://bucket/db//"),
            UrlDefect::Prefix(KeyDefect::EmptySegment)
        );
        assert_eq!(
            defect("s3://bucket//"),
            UrlDefect::Prefix(KeyDefect::EmptySegment)
        );
    }

    #[test]
    fn the_scheme_has_no_case_and_reads_back_lowercase() {
        let upper = url("S3://bucket/x");
        assert_eq!(upper, url("s3://bucket/x"));
        assert_eq!(upper.to_string(), "s3://bucket/x");
        assert_eq!(url("Gs://bucket").to_string(), "gs://bucket");
        assert_eq!(url("AZ://acct/cont").to_string(), "az://acct/cont");
    }

    #[test]
    fn the_prefix_is_percent_decoded_once() {
        assert_eq!(
            prefix_of("s3://bucket/my%20db/a%3Fb%23c%25").as_deref(),
            Some("my db/a?b#c%")
        );
        assert_eq!(prefix_of("s3://bucket/a%2520b").as_deref(), Some("a%20b"));
        assert_eq!(prefix_of("s3://bucket/caf%C3%A9").as_deref(), Some("café"));
        assert_eq!(prefix_of("s3://bucket/café").as_deref(), Some("café"));
        // An encoded `/` is a separator once decoded: keys have no other way to say it.
        assert_eq!(prefix_of("s3://bucket/a%2Fb").as_deref(), Some("a/b"));
        assert_eq!(prefix_of("s3://bucket/a+b").as_deref(), Some("a+b"));
    }

    #[test]
    fn the_display_is_canonical() {
        assert_eq!(
            url("s3://bucket/my%20db/caf%c3%a9").to_string(),
            "s3://bucket/my%20db/caf%C3%A9"
        );
        assert_eq!(url("s3://bucket/a%3fb").to_string(), "s3://bucket/a%3Fb");
        assert_eq!(url("s3://bucket/db/").to_string(), "s3://bucket/db");
        assert_eq!(url("az://acct/cont/x").to_string(), "az://acct/cont/x");
        assert_eq!(
            format!("{:?}", url("gs://bucket/x")),
            "CloudUrl(gs://bucket/x)"
        );
    }

    #[test]
    fn a_non_cloud_scheme_is_refused() {
        for text in [
            "file:///x",
            "s3:bucket",
            "s3:/bucket",
            "memory://",
            "s3a://bucket",
            "https://b/x",
            "bucket/x",
            "",
        ] {
            assert_eq!(defect(text), UrlDefect::Scheme, "{text}");
        }
    }

    #[test]
    fn a_query_or_a_fragment_is_refused() {
        for text in [
            "s3://bucket/x?versionId=1",
            "s3://bucket?region=x",
            "gs://bucket/x#frag",
            "az://a1b/cont?x",
        ] {
            assert_eq!(defect(text), UrlDefect::QueryOrFragment, "{text}");
        }
    }

    #[test]
    fn a_malformed_percent_or_prefix_is_refused() {
        for text in [
            "s3://bucket/a%",
            "s3://bucket/a%2",
            "s3://bucket/a%zz",
            "s3://bucket/a%é0",
        ] {
            assert_eq!(defect(text), UrlDefect::Percent, "{text}");
        }
        assert_eq!(defect("s3://bucket/%FF"), UrlDefect::NotUtf8);
        assert_eq!(
            defect("s3://bucket/a/../b"),
            UrlDefect::Prefix(KeyDefect::DotSegment)
        );
        assert_eq!(
            defect("s3://bucket/./b"),
            UrlDefect::Prefix(KeyDefect::DotSegment)
        );
        assert_eq!(
            defect("s3://bucket/a//b"),
            UrlDefect::Prefix(KeyDefect::EmptySegment)
        );
        assert_eq!(
            defect("s3://bucket/a%00"),
            UrlDefect::Prefix(KeyDefect::ForbiddenChar { ch: '\0' })
        );
        assert_eq!(
            defect("s3://bucket/c:x"),
            UrlDefect::Prefix(KeyDefect::ForbiddenChar { ch: ':' })
        );
        assert_eq!(
            defect("s3://bucket/a%5Cb"),
            UrlDefect::Prefix(KeyDefect::ForbiddenChar { ch: '\\' })
        );
        let long = format!("s3://bucket/{}", "a".repeat(Key::MAX_LEN + 1));
        assert_eq!(
            defect(&long),
            UrlDefect::Prefix(KeyDefect::TooLong {
                len: Key::MAX_LEN + 1
            })
        );
        // At the limit it parses, and a trailing `/` does not count.
        let at = format!("s3://bucket/{}/", "a".repeat(Key::MAX_LEN));
        assert_eq!(
            url(&at).prefix().map(|k| k.as_str().len()),
            Some(Key::MAX_LEN)
        );
    }

    fn name_rule(text: &str) -> &'static str {
        match defect(text) {
            UrlDefect::Name { what, .. } => what,
            other => panic!("{text}: {other:?}"),
        }
    }

    #[test]
    fn s3_bucket_names() {
        for ok in [
            "abc",
            "a-b.c",
            "my.bucket.1",
            &"a".repeat(63),
            "b--x-s3",
            "a1-s3alias",
            "1.2.3.4a",
            "1.2.3",
        ] {
            assert_eq!(url(&format!("s3://{ok}")).bucket(), ok, "{ok}");
        }
        for bad in [
            "",
            "ab",
            &"a".repeat(64),
            "Bucket",
            "my_bucket",
            "-abc",
            "abc-",
            ".abc",
            "abc.",
            "a..b",
            "192.168.5.4",
            "user@bucket",
            "bucket:9000",
            "buck et",
            "bücket",
        ] {
            assert_eq!(
                name_rule(&format!("s3://{bad}/x")),
                "the S3 bucket",
                "{bad}"
            );
        }
    }

    #[test]
    fn gcs_bucket_names() {
        let dotted_max = format!(
            "{}.{}.{}.{}",
            "a".repeat(63),
            "b".repeat(63),
            "c".repeat(63),
            "d".repeat(30)
        );
        assert_eq!(dotted_max.len(), 222);
        for ok in ["abc", "a_b", "a-b.c_d", &"a".repeat(63), &dotted_max] {
            assert_eq!(url(&format!("gs://{ok}")).bucket(), ok, "{ok}");
        }
        let dotted_long = format!("{dotted_max}d");
        let part_long = format!("{}.b", "a".repeat(64));
        for bad in [
            "",
            "ab",
            &"a".repeat(64),
            &dotted_long,
            &part_long,
            "Bucket",
            "_abc",
            "abc_",
            "a..b",
            "10.0.0.1",
            "a b",
        ] {
            assert_eq!(
                name_rule(&format!("gs://{bad}/x")),
                "the GCS bucket",
                "{bad}"
            );
        }
    }

    #[test]
    fn azure_names() {
        for ok in ["abc", "a1b2", &"a".repeat(24)] {
            assert_eq!(url(&format!("az://{ok}/cont")).account(), Some(ok), "{ok}");
        }
        for bad in ["", "ab", &"a".repeat(25), "Acct", "ac-ct", "ac.ct", "ac_ct"] {
            assert_eq!(
                name_rule(&format!("az://{bad}/cont")),
                "the Azure account",
                "{bad}"
            );
        }
        for ok in ["abc", "a-b-c", "1ab", &"a".repeat(63)] {
            assert_eq!(url(&format!("az://acct/{ok}")).bucket(), ok, "{ok}");
        }
        for bad in [
            "ab",
            &"a".repeat(64),
            "Cont",
            "-abc",
            "abc-",
            "a--b",
            "a_b",
            "$root",
            "$web",
        ] {
            assert_eq!(
                name_rule(&format!("az://acct/{bad}/x")),
                "the Azure container",
                "{bad}"
            );
        }
        assert_eq!(defect("az://acct"), UrlDefect::MissingContainer);
        assert_eq!(defect("az://acct/"), UrlDefect::MissingContainer);
        assert_eq!(defect("az://acct//x"), UrlDefect::MissingContainer);
    }

    #[test]
    fn the_message_names_the_rule_and_quotes_the_text() {
        let err = CloudUrl::parse("s3://My_Bucket/x").unwrap_err();
        let message = err.to_string();
        assert!(
            message
                .starts_with("invalid cloud URL \"s3://My_Bucket/x\": the S3 bucket \"My_Bucket\""),
            "{message}"
        );
        assert!(message.contains("lowercase"), "{message}");
        // A control character is escaped, never written raw.
        let err = CloudUrl::parse("s3://bucket/a\u{1b}[2J").unwrap_err();
        assert!(!err.to_string().contains('\u{1b}'), "{err}");
    }

    #[test]
    fn schemes_and_providers() {
        for provider in CloudProvider::ALL {
            assert_eq!(
                CloudProvider::from_scheme(provider.scheme()),
                Some(provider)
            );
            assert_eq!(
                CloudProvider::from_scheme(&provider.scheme().to_ascii_uppercase()),
                Some(provider)
            );
        }
        assert_eq!(CloudProvider::from_scheme("gcs"), None);
        assert_eq!(CloudProvider::from_scheme(""), None);
        assert_eq!(CloudProvider::Gcs.to_string(), "GCS");
        assert_eq!(hex_digit(b'f'), Some(15));
        assert_eq!(hex_digit(b'F'), Some(15));
        assert_eq!(hex_digit(b'9'), Some(9));
        assert_eq!(hex_digit(b'g'), None);
    }

    #[test]
    fn credentials_in_a_refused_url_never_reach_the_error() {
        for text in [
            "s3://AKIAEXAMPLE:s3cr3t@bucket/db",
            "gs://user:s3cr3t@bucket",
            "az://acct:s3cr3t@acct/cont/db",
            "s3://a@b:s3cr3t@bucket/db",
        ] {
            let err = CloudUrl::parse(text).unwrap_err();
            let shown = format!("{err} {err:?}");
            assert!(!shown.contains("s3cr3t"), "{shown}");
            assert!(shown.contains("<redacted>@"), "{shown}");
        }
        // User information ends at the last `@` anywhere: a password can hold a `/`, a `?` or a `#`, so a prefix or a
        // query with an `@` is redacted with it (an over-redaction of a refused URL, never a leak).
        assert_eq!(redact("s3://k:s@bucket/a@b"), "s3://<redacted>@b");
        assert_eq!(redact("s3://bucket/a@b"), "s3://<redacted>@b");
        assert_eq!(
            redact("s3://k:pass/word@bucket/db"),
            "s3://<redacted>@bucket/db"
        );
        assert_eq!(
            redact("s3://k:pa?ss#word@bucket/db"),
            "s3://<redacted>@bucket/db"
        );
        assert_eq!(
            redact("s3://bucket/db?x=@y#z"),
            "s3://<redacted>@y<redacted>"
        );
        assert_eq!(redact("AKID:se://cret@bucket/db"), "<redacted>@bucket/db");
        assert_eq!(
            redact("S3://AKID:se://cret@bucket"),
            "S3://<redacted>@bucket"
        );
        assert_eq!(redact("s3://bucket/db"), "s3://bucket/db");
    }

    #[test]
    fn a_query_or_fragment_in_a_refused_url_never_reaches_the_error() {
        // SPEC §10.2: a SAS token is a query; everything from the first `?` or `#` is replaced.
        for text in [
            "az://acct/cont/db?sv=2021&sig=s3cr3t",
            "s3://bucket/db#s3cr3t",
            "gs://bucket?s3cr3t",
            "S3://bucket/a%3F?s3cr3t/x@y",
            "https://acct.blob.core.windows.net/cont?sig=s3cr3t",
            "acct/cont?sig=s3cr3t",
            "?s3cr3t",
            "#s3cr3t",
            "u:s3cr3t@bucket/db",
            "s3://u:s3?cr3t@bucket/db",
        ] {
            let err = CloudUrl::parse(text).unwrap_err();
            let shown = format!("{err} {err:?}");
            assert!(
                !shown.contains("s3cr3t") && !shown.contains("cr3t"),
                "{text}: {shown}"
            );
            assert!(shown.contains("<redacted>"), "{text}: {shown}");
            assert!(!err.url.contains(['?', '#']), "{text}: {shown}");
        }
        for (text, shown) in [
            (
                "az://acct/cont/db?sv=1&sig=x",
                "az://acct/cont/db<redacted>",
            ),
            ("s3://bucket#frag", "s3://bucket<redacted>"),
            (
                "s3://k:s@bucket/db?x",
                "s3://<redacted>@bucket/db<redacted>",
            ),
            ("bucket/db?x", "bucket/db<redacted>"),
            ("k:s@bucket/db", "<redacted>@bucket/db"),
            ("no-scheme", "no-scheme"),
            ("", ""),
        ] {
            assert_eq!(redact(text), shown, "{text}");
        }
    }

    #[test]
    fn the_canonical_text_encodes_exactly_the_bytes_outside_the_unreserved_set() {
        // SPEC §10.2: letters, digits, `-`, `.`, `_`, `~` and `/` are written as they are, every other byte as %XX.
        for byte in 0x21_u8..=0x7e {
            let ch = char::from(byte);
            let Ok(key) = Key::new(format!("a{ch}b")) else {
                continue;
            };
            let url = CloudUrl {
                prefix: Some(key),
                ..CloudUrl::parse("s3://bucket").unwrap()
            };
            let shown = url.to_string();
            let raw =
                byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~' | b'/');
            let expected = if raw {
                format!("s3://bucket/a{ch}b")
            } else {
                format!("s3://bucket/a%{byte:02X}b")
            };
            assert_eq!(shown, expected, "byte {byte:#04x}");
            assert_eq!(CloudUrl::parse(&shown).unwrap(), url);
        }
    }

    fn any_provider() -> impl Strategy<Value = CloudProvider> {
        prop::sample::select(CloudProvider::ALL.to_vec())
    }

    /// A valid bucket (or account and container) for `provider`, as the text after the scheme.
    fn valid_root(provider: CloudProvider) -> BoxedStrategy<String> {
        match provider {
            CloudProvider::Azure => ("[a-z0-9]{3,24}", "[a-z0-9]{1,20}[a-z0-9]{2}")
                .prop_map(|(account, container)| format!("{account}/{container}"))
                .boxed(),
            _ => "[a-z][a-z0-9-]{1,40}[a-z0-9]".boxed(),
        }
    }

    /// Prefix text: raw characters, `%XX` of any byte in either hex case, encoded and raw `/`.
    fn any_prefix_text() -> impl Strategy<Value = String> {
        let piece = prop_oneof![
            "[^?#%]{1,3}",
            any::<u8>().prop_map(|b| format!("%{b:02X}")),
            any::<u8>().prop_map(|b| format!("%{b:02x}")),
            Just("/".to_owned()),
            Just("%2F".to_owned()),
        ];
        prop::collection::vec(piece, 0..8).prop_map(|pieces| pieces.concat())
    }

    proptest! {
        /// Whatever the text, the parser returns a URL or an error: no panic, and a URL's text parses back to it.
        #[test]
        fn any_text_parses_or_is_refused(text in any::<String>()) {
            if let Ok(parsed) = CloudUrl::parse(&text) {
                prop_assert_eq!(CloudUrl::parse(&parsed.to_string()).unwrap(), parsed);
            }
        }

        /// URL-shaped text, which the generator above rarely produces, under each scheme.
        #[test]
        fn any_cloud_shaped_text_parses_or_is_refused(
            provider in any_provider(),
            rest in "[a-z0-9._/%?#A-Z -]{0,40}",
        ) {
            let text = format!("{}://{rest}", provider.scheme());
            match CloudUrl::parse(&text) {
                Ok(parsed) => {
                    prop_assert_eq!(parsed.provider(), provider);
                    let shown = parsed.to_string();
                    prop_assert_eq!(CloudUrl::parse(&shown).unwrap(), parsed.clone());
                    // Canonical: showing the parsed text again gives the same text.
                    prop_assert_eq!(CloudUrl::parse(&shown).unwrap().to_string(), shown);
                }
                Err(e) => prop_assert_ne!(e.defect, UrlDefect::Scheme),
            }
        }

        /// Under a valid bucket, any prefix text is either refused for the prefix alone or parses to the canonical
        /// fixed point: the name rules never misfire on what follows the bucket.
        #[test]
        fn any_prefix_under_a_valid_bucket_is_canonical_or_refused_for_itself(
            (provider, root) in any_provider().prop_flat_map(|p| (Just(p), valid_root(p))),
            prefix in any_prefix_text(),
            trailing in any::<bool>(),
        ) {
            let mut text = format!("{}://{root}/{prefix}", provider.scheme());
            if trailing {
                text.push('/');
            }
            match CloudUrl::parse(&text) {
                Ok(parsed) => {
                    let shown = parsed.to_string();
                    let again = CloudUrl::parse(&shown).unwrap();
                    prop_assert_eq!(&again, &parsed);
                    prop_assert_eq!(again.to_string(), shown);
                }
                Err(e) => prop_assert!(
                    matches!(e.defect, UrlDefect::Prefix(_) | UrlDefect::Percent | UrlDefect::NotUtf8),
                    "{text:?}: {e}"
                ),
            }
        }

        /// A refused URL is quoted without its user information or anything from its first `?` or `#` (SPEC §10.2),
        /// whatever the scheme, or none. The secret is uppercase, which nothing else drawn here is.
        #[test]
        fn a_refused_url_quotes_no_secret(
            scheme in prop::sample::select(vec!["s3://", "gs://", "az://", "S3://", "https://", ""]),
            name in "[a-z0-9.-]{0,12}",
            rest in "[a-z0-9/%.]{0,12}",
            mark in prop::sample::select(vec!['?', '#']),
            secret in "[A-Z]{8,16}",
            in_user_info in any::<bool>(),
        ) {
            let text = if in_user_info {
                format!("{scheme}user:{secret}@{name}/{rest}")
            } else {
                format!("{scheme}{name}/{rest}{mark}sig={secret}")
            };
            if let Err(err) = CloudUrl::parse(&text) {
                let shown = format!("{err} {err:?}");
                prop_assert!(!shown.contains(&secret), "{text:?}: {shown}");
                prop_assert!(!err.url.contains(['?', '#']), "{text:?}: {shown}");
            }
        }

        /// Any valid key as a prefix, under any valid bucket, round-trips through the canonical text.
        #[test]
        fn any_key_round_trips_as_a_prefix(
            provider in any_provider(),
            segments in prop::collection::vec("[^/\\\\:\\x00-\\x1f\\x7f]{1,12}", 1..5),
            trailing in any::<bool>(),
        ) {
            let segments: Vec<String> = segments
                .into_iter()
                .filter(|s| s != "." && s != "..")
                .collect();
            prop_assume!(!segments.is_empty());
            let key = Key::new(segments.join("/")).unwrap();
            let root = match provider {
                CloudProvider::Azure => "az://acct/cont".to_owned(),
                other => format!("{}://bucket", other.scheme()),
            };
            let url = CloudUrl { prefix: Some(key.clone()), ..CloudUrl::parse(&root).unwrap() };
            let mut text = url.to_string();
            if trailing {
                text.push('/');
            }
            let parsed = CloudUrl::parse(&text).unwrap();
            prop_assert_eq!(parsed.prefix(), Some(&key));
            prop_assert_eq!(parsed, url);
        }
    }
}
