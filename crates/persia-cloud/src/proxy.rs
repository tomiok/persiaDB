//! The proxy a store's requests go through (SPEC §10.3, Proxy): [`Proxy`], or the store's environment read as hyper-util
//! and most tools read it. Persia parses and checks a proxy itself before reqwest sees it, so no library error or
//! `Debug` can show its password, which goes only into `Proxy-Authorization`.

use std::fmt;

use crate::chain::Refusal;
use crate::endpoint::redact;
use crate::environment::Environment;
use crate::secret::Secret;

mod target;

pub(crate) use target::Target;

/// The proxy of [`CloudOptions::proxy`](crate::CloudOptions::proxy): one URL for every request of the store, or none.
/// Without the option, the store's environment names it (SPEC §10.3).
///
/// A proxy is `http://` or `https://` (`host[:port]` with no scheme is `http://`); SOCKS and anything that does not
/// parse fail the open, naming the option, never its text. Its user information (`user:password@`) is sent as
/// `Proxy-Authorization` only, and its `Debug` shows it without that, or a query or fragment.
///
/// ```
/// use persia_cloud::{CloudOptions, Proxy};
///
/// let proxy = Proxy::url("http://user:FAKE-PASSWORD@proxy.internal:3128");
/// assert!(!format!("{proxy:?}").contains("FAKE-PASSWORD"));
/// let options = CloudOptions::new().proxy(proxy);
/// let direct = CloudOptions::new().proxy(Proxy::none()); // whatever the environment says
/// # drop((options, direct));
/// ```
#[derive(Clone)]
pub struct Proxy(Choice);

#[derive(Clone)]
enum Choice {
    Url(Secret),
    None,
}

impl Proxy {
    /// Every request through the proxy `url` names.
    pub fn url(url: impl Into<String>) -> Self {
        Self(Choice::Url(Secret::new(url)))
    }

    /// No proxy, whatever the store's environment says.
    pub fn none() -> Self {
        Self(Choice::None)
    }

    /// Whether the option is a proxy Persia can use, and why not: SPEC §10.3, never quoting it.
    pub(crate) fn check(&self) -> Result<(), &'static str> {
        match &self.0 {
            Choice::Url(url) => Target::parse(url.expose()).map(drop),
            Choice::None => Ok(()),
        }
    }

    /// Its password (or its user, without one), if it has user information, for scrubbing.
    pub(crate) fn secret(&self) -> Option<&str> {
        let Choice::Url(url) = &self.0 else {
            return None;
        };
        // As `redact` finds it: a password can hold a `/`.
        let userinfo = crate::endpoint::user_info(url.expose())?;
        Some(
            userinfo
                .split_once(':')
                .map_or(userinfo, |(_, password)| password),
        )
    }
}

impl fmt::Debug for Proxy {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.0 {
            Choice::Url(url) => f.debug_tuple("Proxy").field(&redact(url.expose())).finish(),
            Choice::None => f.write_str("Proxy(none)"),
        }
    }
}

/// Which proxy each request scheme goes through, and the hosts that go direct.
#[derive(Clone, Default, PartialEq, Eq)]
pub(crate) struct Plan {
    /// For `http://` requests.
    pub(crate) http: Option<Target>,
    /// For `https://` requests.
    pub(crate) https: Option<Target>,
    /// What goes direct, curl's `NO_PROXY` syntax: the environment's list, then the metadata and credential hosts.
    no_proxy: Vec<String>,
    /// Where the proxies came from, for `Debug`: an option, variables' names, or nothing.
    source: String,
}

impl Plan {
    /// The proxies the option says, else the environment's (SPEC §10.3).
    ///
    /// # Errors
    /// [`Refusal`]: the option or a variable is not a proxy Persia can use, named, never quoted.
    pub(crate) fn resolve(
        option: Option<&Proxy>,
        environment: &Environment,
    ) -> Result<Self, Refusal> {
        match option.map(|proxy| &proxy.0) {
            Some(Choice::None) => Ok(Self {
                source: "Proxy::none()".to_owned(),
                ..Self::default()
            }),
            Some(Choice::Url(url)) => {
                let target = Target::parse(url.expose())
                    .map_err(|why| Refusal::new(format!("CloudOptions::proxy: {why}")))?;
                Ok(Self {
                    http: Some(target.clone()),
                    https: Some(target),
                    no_proxy: Vec::new(),
                    source: "CloudOptions::proxy".to_owned(),
                })
            }
            None => Self::from_environment(environment),
        }
    }

    fn from_environment(environment: &Environment) -> Result<Self, Refusal> {
        // A CGI process: `HTTP_PROXY` can come from a request's `Proxy` header (httpoxy), so no variable is trusted.
        if environment.is_set("REQUEST_METHOD") {
            return Ok(Self {
                source: "none (REQUEST_METHOD is set)".to_owned(),
                ..Self::default()
            });
        }
        let parse = |names: &[&str]| -> Result<Option<(String, Target)>, Refusal> {
            environment
                .first_text(names)?
                .map(|(name, text)| {
                    Target::parse(text)
                        .map(|target| (name.to_owned(), target))
                        .map_err(|why| Refusal::new(format!("{name}: {why}")))
                })
                .transpose()
        };
        let all = parse(&["ALL_PROXY", "all_proxy"])?;
        let https = parse(&["HTTPS_PROXY", "https_proxy"])?.or_else(|| all.clone());
        let http = parse(&["HTTP_PROXY", "http_proxy"])?.or(all);
        let no_proxy = environment
            .first_text(&["NO_PROXY", "no_proxy"])?
            .map(|(_, list)| list.to_owned())
            .into_iter()
            .collect();
        let names: Vec<&str> = [&https, &http]
            .into_iter()
            .flatten()
            .map(|(name, _)| name.as_str())
            .collect();
        let source = if names.is_empty() {
            "none".to_owned()
        } else {
            names.join(", ")
        };
        Ok(Self {
            http: http.map(|(_, target)| target),
            https: https.map(|(_, target)| target),
            no_proxy,
            source,
        })
    }

    /// Adds hosts that never go through a proxy: the default metadata hosts and the credential endpoints the store's
    /// environment names (SPEC §10.3).
    pub(crate) fn exclude(&mut self, hosts: impl IntoIterator<Item = String>) {
        self.no_proxy.extend(hosts);
    }

    /// The hosts that go direct, as reqwest's `NoProxy` reads them.
    pub(crate) fn no_proxy(&self) -> String {
        self.no_proxy.join(",")
    }
}

/// Names the proxies' sources, never a proxy's user information or the environment's `NO_PROXY` text.
impl fmt::Debug for Plan {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ProxyPlan")
            .field("source", &self.source)
            .field("http", &self.http.as_ref().map(Target::url))
            .field("https", &self.https.as_ref().map(Target::url))
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(vars: &[(&str, &str)]) -> Environment {
        vars.iter().fold(Environment::empty(), |e, (name, value)| {
            e.with_var(name, value)
        })
    }

    fn urls(plan: &Plan) -> (Option<&str>, Option<&str>) {
        (
            plan.http.as_ref().map(Target::url),
            plan.https.as_ref().map(Target::url),
        )
    }

    #[test]
    fn https_requests_take_https_proxy_then_all_proxy() {
        let plan = Plan::resolve(
            None,
            &env(&[("HTTPS_PROXY", "http://s:1"), ("ALL_PROXY", "http://a:1")]),
        )
        .unwrap();
        assert_eq!(urls(&plan), (Some("http://a:1"), Some("http://s:1")));
        let plan = Plan::resolve(
            None,
            &env(&[("HTTP_PROXY", "http://h:1"), ("all_proxy", "http://a:1")]),
        )
        .unwrap();
        assert_eq!(urls(&plan), (Some("http://h:1"), Some("http://a:1")));
        let plan = Plan::resolve(None, &env(&[])).unwrap();
        assert_eq!(urls(&plan), (None, None));
    }

    #[test]
    fn uppercase_comes_before_lowercase_and_empty_is_unset() {
        let both = env(&[
            ("HTTPS_PROXY", "http://upper:1"),
            ("https_proxy", "http://lower:1"),
        ]);
        let expected = if cfg!(windows) {
            "http://lower:1"
        } else {
            "http://upper:1"
        };
        // On Windows the two are one variable, and the later `with_var` wins.
        assert_eq!(urls(&Plan::resolve(None, &both).unwrap()).1, Some(expected));
        let empty = env(&[("HTTPS_PROXY", ""), ("https_proxy", "http://lower:1")]);
        assert_eq!(
            urls(&Plan::resolve(None, &empty).unwrap()).1,
            Some("http://lower:1")
        );
        let all_empty = env(&[("HTTPS_PROXY", ""), ("HTTP_PROXY", ""), ("ALL_PROXY", "")]);
        assert_eq!(
            urls(&Plan::resolve(None, &all_empty).unwrap()),
            (None, None)
        );
    }

    #[test]
    fn a_cgi_process_uses_no_proxy_from_its_environment() {
        let cgi = env(&[
            ("REQUEST_METHOD", "GET"),
            ("HTTP_PROXY", "http://attacker:1"),
            ("HTTPS_PROXY", "http://s:1"),
        ]);
        let plan = Plan::resolve(None, &cgi).unwrap();
        assert_eq!(urls(&plan), (None, None));
        // An empty REQUEST_METHOD is unset, as every variable.
        let not_cgi = env(&[("REQUEST_METHOD", ""), ("HTTP_PROXY", "http://h:1")]);
        assert_eq!(
            urls(&Plan::resolve(None, &not_cgi).unwrap()).0,
            Some("http://h:1")
        );
        // The option is not the environment: it applies in a CGI process too.
        let plan = Plan::resolve(Some(&Proxy::url("http://p:1")), &cgi).unwrap();
        assert_eq!(urls(&plan), (Some("http://p:1"), Some("http://p:1")));
    }

    #[test]
    fn a_bad_variable_fails_naming_it_never_quoting_it() {
        for (name, value) in [
            ("HTTPS_PROXY", "socks5://user:FAKE-PASSWORD@proxy:1080"),
            ("http_proxy", "http://user:FAKE-PASSWORD@proxy/x"),
            ("ALL_PROXY", "ftp://FAKE-PASSWORD"),
        ] {
            let refusal = Plan::resolve(None, &env(&[(name, value)])).unwrap_err();
            let shown = refusal.reason();
            assert!(shown.starts_with(name), "{shown}");
            assert!(!shown.contains("FAKE-PASSWORD"), "{shown}");
        }
        let refusal =
            Plan::resolve(Some(&Proxy::url("socks5://u:FAKE-PASSWORD@p")), &env(&[])).unwrap_err();
        assert!(
            refusal.reason().starts_with("CloudOptions::proxy: SOCKS"),
            "{}",
            refusal.reason()
        );
    }

    #[test]
    fn the_option_replaces_the_environment_and_none_turns_it_off() {
        let environment = env(&[("HTTPS_PROXY", "http://s:1"), ("NO_PROXY", "example.com")]);
        let plan = Plan::resolve(Some(&Proxy::none()), &environment).unwrap();
        assert_eq!(urls(&plan), (None, None));
        let plan = Plan::resolve(Some(&Proxy::url("p:2")), &environment).unwrap();
        assert_eq!(urls(&plan), (Some("http://p:2"), Some("http://p:2")));
        // NO_PROXY belongs to the environment's proxies.
        assert_eq!(plan.no_proxy(), "");
    }

    #[test]
    fn no_proxy_lists_the_environment_then_the_excluded_hosts() {
        let environment = env(&[
            ("HTTPS_PROXY", "http://s:1"),
            ("no_proxy", "example.com,.internal"),
        ]);
        let mut plan = Plan::resolve(None, &environment).unwrap();
        plan.exclude(["169.254.169.254".to_owned(), "localhost".to_owned()]);
        assert_eq!(
            plan.no_proxy(),
            "example.com,.internal,169.254.169.254,localhost"
        );
    }

    #[test]
    fn debug_shows_no_password_and_no_no_proxy_text() {
        let environment = env(&[
            ("HTTPS_PROXY", "http://user:FAKE-PASSWORD@proxy:3128"),
            ("NO_PROXY", "FAKE-NO-PROXY-HOST"),
        ]);
        let plan = Plan::resolve(None, &environment).unwrap();
        let shown = format!("{plan:?} {:?}", plan.https);
        assert!(
            shown.contains("HTTPS_PROXY") && shown.contains("http://proxy:3128"),
            "{shown}"
        );
        assert!(
            !shown.contains("FAKE-PASSWORD") && !shown.contains("FAKE-NO-PROXY-HOST"),
            "{shown}"
        );
        assert!(!shown.contains("Basic"), "{shown}");
        let proxy = Proxy::url("http://user:FAKE-PASSWORD@proxy:3128/?x#y");
        let shown = format!("{proxy:?} {:?}", Proxy::none());
        assert_eq!(
            shown,
            r#"Proxy("http://<redacted>@proxy:3128/<redacted>") Proxy(none)"#
        );
    }
}
