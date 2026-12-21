//! An error's text and its causes, for failure messages (ROADMAP 10.5.60). The engine's errors leave their cause to
//! `source()` (ROADMAP 10.5.58), so `{e}` alone shows no cause. The same function as the `chain.rs` of the crates'
//! test support, whose unit test covers it (the targets are `test = false`); `xtask`'s
//! `chain_helper_copies_are_one_helper` keeps them equal.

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
