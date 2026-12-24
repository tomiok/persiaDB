//! The endpoints a store is given (SPEC §10.3, Endpoints): `CloudOptions::endpoint` and the credential endpoints of
//! its environment are `http(s)://host[:port][/path]`. User information, a query or a fragment could carry a
//! credential into a log line or an error, so they fail the open (SPEC §10.1.2, Secrets). Parsed by hand: no URL crate
//! is a dependency.

use std::net::{IpAddr, Ipv6Addr};

use crate::secret::REDACTED;

/// The rule an endpoint breaks, for an error message.
pub(crate) const ENDPOINT_RULE: &str =
    "an endpoint is http(s)://host[:port][/path], with no user information, query or fragment";

/// An endpoint's scheme.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Scheme {
    Http,
    Https,
}

/// An endpoint as parsed: its scheme and host (an IPv6 address without its brackets).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Endpoint {
    pub(crate) scheme: Scheme,
    pub(crate) host: String,
}

impl Endpoint {
    /// Parses `text` as `http(s)://host[:port][/path]`.
    ///
    /// # Errors
    /// The rule `text` breaks: no scheme or another than `http` and `https` (any case), user information (an `@`
    /// anywhere), a query, a fragment, an empty or malformed host, a port that is not 1 to 65535.
    pub(crate) fn parse(text: &str) -> Result<Self, &'static str> {
        if text.contains(['?', '#']) {
            return Err("an endpoint has no query or fragment ('?' or '#')");
        }
        let (scheme, rest) = text
            .split_once("://")
            .ok_or("an endpoint starts with http:// or https://")?;
        let scheme = if scheme.eq_ignore_ascii_case("http") {
            Scheme::Http
        } else if scheme.eq_ignore_ascii_case("https") {
            Scheme::Https
        } else {
            return Err("an endpoint starts with http:// or https://");
        };
        // An `@` anywhere, not just before the first `/`: a password can hold a `/`, and `redact` takes everything
        // before the last `@` as user information, so an `@` in a path would show a host requests never go to.
        if rest.contains('@') {
            return Err(
                "an endpoint has no user information ('user:password@') and no `@` in its path",
            );
        }
        let authority = rest.split('/').next().unwrap_or_default();
        let host = host_port(authority)?;
        Ok(Self {
            scheme,
            host: host.to_owned(),
        })
    }
}

/// The host of `authority` (`host[:port]`, `[v6][:port]`), checked: a name of ASCII letters, digits, `-`, `.` and `_`,
/// or an IP address; a port of 1 to 65535.
pub(crate) fn host_port(authority: &str) -> Result<&str, &'static str> {
    const BAD_HOST: &str = "an endpoint's host is a name or an IP address";
    let (host, port) = if let Some(bracketed) = authority.strip_prefix('[') {
        let (v6, after) = bracketed.split_once(']').ok_or(BAD_HOST)?;
        v6.parse::<Ipv6Addr>().map_err(|_| BAD_HOST)?;
        let port = match after {
            "" => None,
            after => Some(after.strip_prefix(':').ok_or(BAD_HOST)?),
        };
        (v6, port)
    } else {
        match authority.split_once(':') {
            Some((host, port)) => (host, Some(port)),
            None => (authority, None),
        }
    };
    let name_like = host
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_'));
    if host.is_empty() || !(name_like || host.parse::<IpAddr>().is_ok()) {
        return Err(BAD_HOST);
    }
    if let Some(port) = port
        && !(port.bytes().all(|b| b.is_ascii_digit())
            && port.parse::<u16>().is_ok_and(|port| port != 0))
    {
        return Err("an endpoint's port is a number from 1 to 65535");
    }
    Ok(host)
}

/// `text` as it may be shown (a `Debug`): its user information replaced by `<redacted>`, taken as everything before
/// its last `@` anywhere, since a password can hold a `/`, a `?` or a `#` (an AWS secret key often holds a `/`); then
/// everything from the first `?` or `#` after that `@` replaced too. A path or a query with an `@` is redacted with
/// it: over-redaction, never a leak (SPEC §10.1.2, Secrets).
pub(crate) fn redact(text: &str) -> String {
    let (mut shown, rest) = match split_scheme(text) {
        Some((scheme, rest)) => (format!("{scheme}://"), rest),
        None => (String::new(), text),
    };
    let tail = match rest.rsplit_once('@') {
        Some((_, tail)) => {
            shown.push_str(REDACTED);
            shown.push('@');
            tail
        }
        None => rest,
    };
    match tail.find(['?', '#']).and_then(|cut| tail.get(..cut)) {
        Some(head) => {
            shown.push_str(head);
            shown.push_str(REDACTED);
        }
        None => shown.push_str(tail),
    }
    shown
}

/// `text` split at its first `://` when what precedes it is a scheme; a `://` in a password is no scheme's, so the
/// password is not shown as one.
fn split_scheme(text: &str) -> Option<(&str, &str)> {
    text.split_once("://")
        .filter(|(scheme, _)| is_scheme(scheme))
}

/// A URI scheme (RFC 3986): a letter, then letters, digits, `+`, `-` and `.`.
pub(crate) fn is_scheme(text: &str) -> bool {
    let mut chars = text.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphabetic())
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
}

/// The user information of `text` as [`redact`] finds it (everything before its last `@`), for scrubbing.
pub(crate) fn user_info(text: &str) -> Option<&str> {
    let rest = split_scheme(text).map_or(text, |(_, rest)| rest);
    rest.rsplit_once('@').map(|(user_info, _)| user_info)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn endpoints_of_the_documented_form_parse() {
        for (text, scheme, host) in [
            ("http://127.0.0.1:9000", Scheme::Http, "127.0.0.1"),
            ("https://s3.example.com", Scheme::Https, "s3.example.com"),
            (
                "HTTPS://minio.local:443/base/path",
                Scheme::Https,
                "minio.local",
            ),
            (
                "http://[fd00:ec2::23]/v1/credentials",
                Scheme::Http,
                "fd00:ec2::23",
            ),
            ("http://[::1]:80", Scheme::Http, "::1"),
            (
                "http://localhost:42356/msi/token",
                Scheme::Http,
                "localhost",
            ),
            (
                "https://login_host.example/",
                Scheme::Https,
                "login_host.example",
            ),
        ] {
            assert_eq!(
                Endpoint::parse(text),
                Ok(Endpoint {
                    scheme,
                    host: host.to_owned()
                }),
                "{text}"
            );
        }
    }

    #[test]
    fn user_information_a_query_or_a_fragment_is_refused() {
        // Each refused for what it is, so the error says why.
        for (text, why) in [
            (
                "http://user:FAKE-PASSWORD@127.0.0.1:9000",
                "user information",
            ),
            ("https://user@host", "user information"),
            ("https://host/path?sig=FAKE", "query"),
            ("https://host/#frag", "fragment"),
        ] {
            let refused = Endpoint::parse(text).unwrap_err();
            assert!(
                refused.contains(why) && !refused.contains("FAKE"),
                "{text}: {refused}"
            );
        }
        for text in [
            "http://user:FAKE-PASSWORD@127.0.0.1:9000",
            "https://user@host",
            "http://user/x@host",
            "http://host/FAKE@x",
            "https://host/path?sig=FAKE",
            "https://host/#frag",
            "https://host?x",
            "ftp://host",
            "host:9000",
            "http://",
            "http://:9000",
            "http://host:0",
            "http://host:65536",
            "http://host:12a",
            "http://ho st",
            "http://[::1",
            "http://[nothex]:80",
            "http://[::1]x",
        ] {
            assert!(Endpoint::parse(text).is_err(), "{text}");
        }
    }

    #[test]
    fn redact_hides_user_information_and_everything_from_a_query_or_fragment() {
        for (text, shown) in [
            ("http://127.0.0.1:9000", "http://127.0.0.1:9000"),
            ("http://u:p@h:1/x", "http://<redacted>@h:1/x"),
            ("https://h/x?sig=FAKE", "https://h/x<redacted>"),
            ("https://h#frag", "https://h<redacted>"),
            ("https://u:p?q@h/x", "https://<redacted>@h/x"),
            ("u:FAKE@proxy:3128", "<redacted>@proxy:3128"),
            ("proxy?x/y@z", "<redacted>@z"),
            ("http://k:pass/word@h/x", "http://<redacted>@h/x"),
            (
                "http://k:FAKE#SE?CRET@h/x?y",
                "http://<redacted>@h/x<redacted>",
            ),
            ("https://h/x?a=@b", "https://<redacted>@b"),
            // A `://` in a password is no scheme: the password is not shown as one.
            ("user:p4ss://w0rd@proxy:3128", "<redacted>@proxy:3128"),
            ("http://user:p4ss://w0rd@proxy", "http://<redacted>@proxy"),
            ("", ""),
        ] {
            assert_eq!(redact(text), shown, "{text}");
        }
    }
}
