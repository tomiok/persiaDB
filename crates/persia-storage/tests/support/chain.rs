//! An error's text and its causes, for failure messages (ROADMAP 10.5.60). This crate's errors leave their cause to
//! `source()` (ROADMAP 10.5.58), so `{e}` alone shows no cause. One helper per crate: a shared one would be a
//! dev-dependency the packaged tests cannot find (the `package-tests` job).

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
