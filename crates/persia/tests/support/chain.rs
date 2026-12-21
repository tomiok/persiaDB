//! An error's text and its causes, for test failure messages (ROADMAP 10.5.60). The errors of `persia-engine` and
//! `persia-storage` leave their cause to `source()` since ROADMAP 10.5.58, as `persia-blob`'s did already, so `{e}`
//! alone shows no cause. Not for a `persia::Error`: its message already holds its causes, so print it with `{e}`.
//!
//! One file, copied into each crate whose tests use it: a published crate's tests include nothing outside its
//! directory, and a shared crate would be an unpublished dev-dependency, which a published package's tests cannot
//! build with (ADR-0063, why `persia-engine-tests` exists). `xtask`'s `chain_helper_copies_are_one_helper` keeps
//! the copies equal.

use std::error::Error;

/// `error`'s text, then the text of each of its causes (the chain of `source()`), joined by `: `.
pub fn chain(error: &dyn Error) -> String {
    let mut text = error.to_string();
    let mut next = error.source();
    while let Some(cause) = next {
        text.push_str(": ");
        text.push_str(&cause.to_string());
        next = cause.source();
    }
    text
}

/// An error of one level of a test chain: its text, and its cause.
#[derive(Debug)]
struct Level(&'static str, Option<Box<Level>>);

impl std::fmt::Display for Level {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.0)
    }
}

impl Error for Level {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        self.1
            .as_deref()
            .map(|level| level as &(dyn Error + 'static))
    }
}

#[test]
fn chain_prints_each_level_once_in_order() {
    let inner = Level("inner", None);
    let middle = Level("middle", Some(Box::new(inner)));
    let outer = Level("outer", Some(Box::new(middle)));
    assert_eq!(chain(&outer), "outer: middle: inner");
    assert_eq!(chain(&Level("alone", None)), "alone");
}
