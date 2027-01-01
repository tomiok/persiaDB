//! One proxy as text (SPEC §10.3, Proxy): from the environment or an option, parsed by hand. In a file of its own, with
//! nothing of the libraries in it, so the fuzz target `proxy_value` compiles it by path (ROADMAP 12.1.33).

use std::fmt;

use crate::endpoint::host_port;
use crate::percent;
use crate::secret::Secret;

/// The rule a proxy's user information breaks.
const BAD: &str =
    "a proxy's user information has a % not followed by two hex digits, or is not UTF-8";

/// A checked proxy: its scheme, host and port, and its user information as the `Proxy-Authorization` value.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Target {
    /// `http://host[:port]` or `https://host[:port]`: no user information, nothing after the authority.
    url: String,
    /// `Basic <base64(user:password)>`.
    authorization: Option<Secret>,
}

impl Target {
    /// Parses a proxy as hyper-util's matcher reads one, but refusing what it would silently drop.
    ///
    /// # Errors
    /// Why it is refused, never quoting it.
    pub(crate) fn parse(text: &str) -> Result<Self, &'static str> {
        let (scheme, rest) = match text.split_once("://") {
            Some((scheme, rest)) if crate::endpoint::is_scheme(scheme) => {
                (scheme.to_ascii_lowercase(), rest)
            }
            _ => ("http".to_owned(), text),
        };
        match scheme.as_str() {
            "http" | "https" => {}
            "socks4" | "socks4a" | "socks5" | "socks5h" => {
                return Err("SOCKS proxies are not supported: only http:// and https://");
            }
            _ => return Err("a proxy is http:// or https://"),
        }
        if rest.contains(['?', '#']) {
            return Err("a proxy has no query or fragment");
        }
        let (authority, path) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
        if !matches!(path, "" | "/") {
            return Err("a proxy has no path");
        }
        let (userinfo, host_and_port) = match authority.split_once('@') {
            Some((userinfo, host_and_port)) => (Some(userinfo), host_and_port),
            None => (None, authority),
        };
        if host_and_port.contains('@') {
            return Err("a proxy's user information is percent-encoded: write '@' as %40");
        }
        host_port(host_and_port).map_err(|_| "a proxy is http(s)://[user:password@]host[:port]")?;
        let authorization = userinfo
            .map(|userinfo| {
                let (user, password) = userinfo.split_once(':').unwrap_or((userinfo, ""));
                let user = percent::decoded(user).ok_or(BAD)?;
                let password = percent::decoded(password).ok_or(BAD)?;
                Ok::<_, &'static str>(Secret::new(format!(
                    "Basic {}",
                    base64(format!("{user}:{password}").as_bytes())
                )))
            })
            .transpose()?;
        Ok(Self {
            url: format!("{scheme}://{host_and_port}"),
            authorization,
        })
    }

    /// The proxy for reqwest, built from Persia's checked text: its URL has no user information, so neither its
    /// `Debug` nor an error of reqwest can show the password.
    pub(crate) fn url(&self) -> &str {
        &self.url
    }

    /// The `Proxy-Authorization` value, if the proxy has user information.
    pub(crate) fn authorization(&self) -> Option<&str> {
        self.authorization.as_ref().map(Secret::expose)
    }
}

impl fmt::Debug for Target {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Target")
            .field("url", &self.url)
            .field("authorization", &self.authorization)
            .finish()
    }
}

/// Standard base64 with padding (RFC 4648 §4), for `Proxy-Authorization: Basic`.
fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let sextet =
        |index: u32| char::from(ALPHABET.get((index & 63) as usize).copied().unwrap_or(b'='));
    let mut out = String::with_capacity(bytes.len().div_ceil(3).saturating_mul(4));
    for chunk in bytes.chunks(3) {
        let [a, b, c] = [0, 1, 2].map(|i| chunk.get(i).copied().map_or(0, u32::from));
        let triple = (a << 16) | (b << 8) | c;
        out.push(sextet(triple >> 18));
        out.push(sextet(triple >> 12));
        out.push(if chunk.len() > 1 {
            sextet(triple >> 6)
        } else {
            '='
        });
        out.push(if chunk.len() > 2 { sextet(triple) } else { '=' });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_matches_rfc_4648() {
        for (input, encoded) in [
            ("", ""),
            ("f", "Zg=="),
            ("fo", "Zm8="),
            ("foo", "Zm9v"),
            ("foob", "Zm9vYg=="),
            ("fooba", "Zm9vYmE="),
            ("foobar", "Zm9vYmFy"),
            ("Aladdin:open sesame", "QWxhZGRpbjpvcGVuIHNlc2FtZQ=="),
        ] {
            assert_eq!(base64(input.as_bytes()), encoded, "{input}");
        }
    }

    #[test]
    fn proxies_parse_as_curl_and_hyper_util_read_them() {
        for (text, url, auth) in [
            ("http://proxy:3128", "http://proxy:3128", None),
            ("proxy:3128", "http://proxy:3128", None),
            ("proxy.internal", "http://proxy.internal", None),
            ("HTTPS://proxy:443/", "https://proxy:443", None),
            ("http://[::1]:8080", "http://[::1]:8080", None),
            (
                "http://Aladdin:open%20sesame@proxy:3128",
                "http://proxy:3128",
                Some("Basic QWxhZGRpbjpvcGVuIHNlc2FtZQ=="),
            ),
            ("user@proxy", "http://proxy", Some("Basic dXNlcjo=")),
        ] {
            let target = Target::parse(text).unwrap();
            assert_eq!(target.url(), url, "{text}");
            assert_eq!(target.authorization(), auth, "{text}");
        }
    }

    #[test]
    fn socks_and_malformed_proxies_are_refused_without_quoting_them() {
        for text in [
            "socks5://user:FAKE-PASSWORD@proxy:1080",
            "SOCKS5H://proxy:1080",
            "socks4://proxy",
            "socks4a://proxy",
            "ftp://proxy",
            "http://user:FAKE-PASSWORD@proxy:3128/path",
            "http://proxy:3128?FAKE-PASSWORD",
            "http://proxy#FAKE-PASSWORD",
            "http://a@b@proxy",
            "http://user:%zz@proxy",
            "http://proxy:99999",
            "http://",
            "http://pro xy",
        ] {
            let why = Target::parse(text).unwrap_err();
            assert!(
                !why.contains("FAKE-PASSWORD") && !why.contains("proxy:"),
                "{text}: {why}"
            );
        }
        assert!(
            Target::parse("socks5://proxy")
                .unwrap_err()
                .contains("SOCKS")
        );
    }
}
