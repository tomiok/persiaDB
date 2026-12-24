//! [`Environment`]: the variables a store reads its configuration from (SPEC §10.3).

use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::fmt;

use crate::chain::Refusal;

/// The environment variables a store reads its configuration from (SPEC §10.3): by default a snapshot of the process
/// environment taken when the store is opened, or the one [`CloudOptions::environment`](crate::CloudOptions::environment)
/// gives. The store reads only the variables SPEC §10.3 lists from it, never from the process (the reads its libraries
/// make themselves are listed there too).
///
/// A variable set to the empty string counts as unset. On Windows, names compare without ASCII case, as the
/// operating system's do. Its `Debug` shows the variables' names, never their values.
///
/// ```
/// use persia_cloud::Environment;
///
/// let environment = Environment::empty()
///     .with_var("AWS_REGION", "eu-west-1")
///     .with_var("AWS_ACCESS_KEY_ID", "FAKE-AKID")
///     .with_var("AWS_SECRET_ACCESS_KEY", "FAKE-SECRET")
///     .without_var("AWS_REGION");
/// let shown = format!("{environment:?}");
/// assert!(shown.contains("AWS_ACCESS_KEY_ID") && !shown.contains("FAKE-SECRET"));
/// ```
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Environment {
    /// By name, folded to uppercase on Windows.
    vars: BTreeMap<OsString, OsString>,
}

impl Environment {
    /// A snapshot of the process environment now.
    pub fn from_process() -> Self {
        std::env::vars_os().fold(Self::empty(), |environment, (name, value)| {
            environment.with_var(name, value)
        })
    }

    /// No variables: a store opened with it reads nothing from its machine but what SPEC §10.3 lists as read by the
    /// libraries.
    pub fn empty() -> Self {
        Self::default()
    }

    /// This environment with `name` set to `value` (replacing what it had). An empty value counts as unset.
    #[must_use]
    pub fn with_var(mut self, name: impl Into<OsString>, value: impl Into<OsString>) -> Self {
        self.vars.insert(fold(name.into()), value.into());
        self
    }

    /// This environment without `name`.
    #[must_use]
    pub fn without_var(mut self, name: impl AsRef<OsStr>) -> Self {
        self.vars.remove(&fold(name.as_ref().to_owned()));
        self
    }

    /// The value of `name`, `None` when unset or empty.
    pub(crate) fn get(&self, name: &str) -> Option<&OsStr> {
        self.vars
            .get(&fold(OsString::from(name)))
            .map(OsString::as_os_str)
            .filter(|value| !value.is_empty())
    }

    /// Whether `name` is set to a non-empty value.
    pub(crate) fn is_set(&self, name: &str) -> bool {
        self.get(name).is_some()
    }

    /// The value of `name` as text: `None` when unset or empty, a refusal naming the variable (never its value) when
    /// it is not UTF-8 (SPEC §10.3).
    pub(crate) fn text(&self, name: &str) -> Result<Option<&str>, Refusal> {
        self.get(name)
            .map(|value| {
                value
                    .to_str()
                    .ok_or_else(|| Refusal::new(format!("{name} is not UTF-8")))
            })
            .transpose()
    }

    /// The first of `names` that is set, with its name.
    pub(crate) fn first_text<'n>(
        &self,
        names: &[&'n str],
    ) -> Result<Option<(&'n str, &str)>, Refusal> {
        for &name in names {
            if let Some(value) = self.text(name)? {
                return Ok(Some((name, value)));
            }
        }
        Ok(None)
    }

    /// Every value that is text, for scrubbing (SPEC §10.1.2, Secrets).
    pub(crate) fn values(&self) -> impl Iterator<Item = &str> {
        self.vars.values().filter_map(|value| value.to_str())
    }
}

/// A name as the map keeps it: as it is, or in ASCII uppercase on Windows, whose names have no case.
fn fold(name: OsString) -> OsString {
    if cfg!(windows) {
        name.to_ascii_uppercase()
    } else {
        name
    }
}

impl fmt::Debug for Environment {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Environment")
            .field("names", &self.vars.keys().collect::<Vec<_>>())
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn with_and_without_set_and_unset() {
        let environment = Environment::empty()
            .with_var("A_NAME", "one")
            .with_var("A_NAME", "two")
            .with_var("OTHER", "x");
        assert_eq!(environment.text("A_NAME").unwrap(), Some("two"));
        let environment = environment.without_var("A_NAME");
        assert_eq!(environment.get("A_NAME"), None);
        assert!(environment.is_set("OTHER"));
        assert!(!Environment::empty().is_set("OTHER"));
    }

    #[test]
    fn an_empty_value_is_unset() {
        let environment = Environment::empty().with_var("AWS_REGION", "");
        assert_eq!(environment.get("AWS_REGION"), None);
        assert_eq!(environment.text("AWS_REGION").unwrap(), None);
        assert!(!environment.is_set("AWS_REGION"));
        // ...and the next name is taken, as when it is unset.
        let environment = environment.with_var("aws_region", "eu-west-1");
        assert_eq!(
            environment
                .first_text(&["AWS_REGION", "aws_region"])
                .unwrap(),
            Some(("aws_region", "eu-west-1"))
        );
    }

    #[test]
    fn names_have_case_only_where_the_system_gives_them_one() {
        let environment = Environment::empty().with_var("aws_region", "eu-west-1");
        assert_eq!(
            environment.get("AWS_REGION").is_some(),
            cfg!(windows),
            "{environment:?}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_value_that_is_not_utf8_is_refused_by_name_when_text_is_needed() {
        use std::os::unix::ffi::OsStringExt;
        let value = OsString::from_vec(vec![b'F', b'A', b'K', b'E', 0xff]);
        let environment = Environment::empty().with_var("HOME", value);
        assert!(environment.get("HOME").is_some());
        let refusal = environment.text("HOME").unwrap_err();
        assert_eq!(refusal.reason(), "HOME is not UTF-8");
        assert_eq!(environment.values().count(), 0);
    }

    #[test]
    fn from_process_is_a_snapshot_of_the_process() {
        let snapshot = Environment::from_process();
        // Every process variable whose name and value are text is there, under its name.
        for (name, value) in std::env::vars_os() {
            let (Some(name), Some(value)) = (name.to_str(), value.to_str()) else {
                continue;
            };
            if !value.is_empty() {
                assert_eq!(snapshot.text(name).unwrap(), Some(value), "{name}");
            }
        }
    }

    #[test]
    fn debug_shows_names_never_values() {
        let environment = Environment::empty()
            .with_var("AWS_SECRET_ACCESS_KEY", "FAKE-SECRET-VALUE-1")
            .with_var("HTTPS_PROXY", "http://user:FAKE-PASSWORD@proxy:3128");
        let shown = format!("{environment:?} {environment:#?}");
        assert!(shown.contains("AWS_SECRET_ACCESS_KEY"), "{shown}");
        assert!(shown.contains("HTTPS_PROXY"), "{shown}");
        assert!(!shown.contains("FAKE-SECRET-VALUE-1"), "{shown}");
        assert!(!shown.contains("FAKE-PASSWORD"), "{shown}");
    }
}
