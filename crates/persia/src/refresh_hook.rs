//! The test hook of `Db::refresh` (ADR-0064 item 14 and its 2026-11-28 amendment): where a refresh is, so a test can
//! hold it inside its pack refresh and look at the database from another thread.

use std::fmt;
use std::sync::Arc;

/// Test hook: where a [`Db::refresh`](crate::Db::refresh) of a read-only database is, so a test can hold it there.
#[doc(hidden)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum RefreshStep {
    /// The documents were opened again; the state lock is not held yet, so lookups on other threads go on.
    Reopened,
    /// Under the write side of the state lock: the reopened documents are in, the pack refresh is about to read the
    /// pack (ADR-0064 item 14: lookups wait here until the refresh ends).
    RefreshingPack,
}

/// Test hook: called by [`Db::refresh`](crate::Db::refresh) at each [`RefreshStep`], on the caller's thread. A hook
/// that blocks holds the refresh there. A hook must not panic: at [`RefreshStep::RefreshingPack`] the new documents
/// are in and the pack is not yet refreshed, and an unwind there would leave the two unpaired under a lock the
/// lookups take ignoring poison (the mix SPEC §10.6 rules out); signal the test through a channel or a barrier and
/// assert on its thread.
#[doc(hidden)]
#[derive(Clone)]
pub struct RefreshHook(pub Arc<dyn Fn(RefreshStep) + Send + Sync>);

impl fmt::Debug for RefreshHook {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("RefreshHook")
    }
}
