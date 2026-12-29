//! What the server keeps for one call while its handler runs (SPEC §14 "the stop"; ROADMAP 13.0.10).
//!
//! The request-id service holds a call's future and may end the call itself: at the stop bound it answers a call
//! that is still open, and drops its future. Whether it may do so is the handler's to say, and the handler is
//! several layers below, behind tonic's generated code. So the service runs each call's future inside a
//! [`Call`], and the node marks it from within: [`Call::wrote`] once the call has queued a write, which runs to its
//! end, so the call is awaited and its own handler answers it (ADR-0064 item 13). A task-local and not a request extension, so that
//! the node's one path of writes marks it without every handler passing it down.
//!
//! The second mark is [`Call::entered`], set when the call's handler starts: the transport reads a unary call's
//! message before that, inside the same future, and the service times that read (SPEC §12.2 "Load limits";
//! ROADMAP 13.0.41).

use std::future::Future;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

tokio::task_local! {
    /// The call whose future the current task is polling: set by [`Call::scope`], for that future alone.
    static CALL: Arc<Call>;
}

/// The marks of one call. Each is set once and never unset.
#[derive(Debug, Default)]
pub(crate) struct Call {
    /// Whether the call queued a write job.
    wrote: AtomicBool,
    /// Whether the call's handler started: its request has arrived.
    entered: AtomicBool,
}

impl Call {
    /// `future`, as the future of this call: the marks made while it is polled are this call's.
    pub(crate) fn scope<F: Future>(self: &Arc<Self>, future: F) -> impl Future<Output = F::Output> {
        CALL.scope(Arc::clone(self), future)
    }

    /// Marks the call that is running as one that queued a write. Outside a call (a unit test that calls a handler
    /// with no service around it) there is none to mark.
    pub(crate) fn wrote() {
        // `Err` is "no call": nothing to mark.
        CALL.try_with(|call| call.wrote.store(true, Ordering::Release))
            .ok();
    }

    /// Whether the call queued a write: its job runs to its end, so the call is awaited and never cut.
    pub(crate) fn has_written(&self) -> bool {
        self.wrote.load(Ordering::Acquire)
    }

    /// Marks the call that is running as one whose handler started. Outside a call there is none to mark.
    pub(crate) fn entered() {
        CALL.try_with(|call| call.entered.store(true, Ordering::Release))
            .ok();
    }

    /// Whether the call's handler started: the transport has read what it reads of the request before that.
    pub(crate) fn has_entered(&self) -> bool {
        self.entered.load(Ordering::Acquire)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block_on<F: Future>(future: F) -> F::Output {
        tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap()
            .block_on(future)
    }

    /// A mark reaches the call whose future is running, and no other.
    #[test]
    fn a_mark_is_the_running_calls() {
        let (first, second) = (Arc::new(Call::default()), Arc::new(Call::default()));
        block_on(first.scope(async { Call::wrote() }));
        block_on(second.scope(async { Call::entered() }));
        assert!(first.has_written() && !first.has_entered());
        assert!(!second.has_written() && second.has_entered());
    }

    /// Outside a call a mark is dropped: a handler that a unit test calls directly still runs.
    #[test]
    fn a_mark_outside_a_call_does_nothing() {
        Call::wrote();
        Call::entered();
    }
}
