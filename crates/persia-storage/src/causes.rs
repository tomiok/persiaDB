//! A printer for an error and its causes (ROADMAP 10.5.58). This crate's errors follow the Rust API guideline: a
//! cause is returned from `source()` and left out of the error's own text, so text that stands alone (a log line, or
//! an error held by its text inside another's) prints the chain with [`Causes`].

use std::error::Error;
use std::fmt;

/// An error, then each of its causes (the chain of `source()`), joined by `: `, as anyhow's `{:#}` prints them.
pub(crate) struct Causes<'a>(pub(crate) &'a (dyn Error + 'static));

impl fmt::Display for Causes<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)?;
        let mut next = self.0.source();
        while let Some(cause) = next {
            write!(f, ": {cause}")?;
            next = cause.source();
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::io;

    use super::*;

    #[derive(Debug, thiserror::Error)]
    #[error("outer")]
    struct Outer(#[source] io::Error);

    #[test]
    fn an_error_is_printed_with_each_of_its_causes_once() {
        let error = Outer(io::Error::other("disk on fire"));
        assert_eq!(Causes(&error).to_string(), "outer: disk on fire");
        let plain = io::Error::other("alone");
        assert_eq!(Causes(&plain).to_string(), "alone");
    }
}
