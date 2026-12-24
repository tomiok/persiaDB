//! The capture harness (`common::capture`) sees every event of its own thread, whatever another thread hit first. A
//! binary of its own, so the interleaving below runs in a fresh process where, without the harness's global
//! subscriber, the capture would be the only one registered: the case in which tracing caches a callsite's interest
//! from the default of the thread that hit it first.

#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

mod common;

use common::capture::Capture;

/// One callsite, hit from two threads.
fn probe(from: &str) {
    tracing::debug!(from, "probe");
}

#[test]
fn a_capture_sees_a_callsite_that_a_thread_with_no_subscriber_hit_first() {
    let capture = Capture::default();
    capture.during(|| {
        // A thread with no subscriber of its own hits the callsite first.
        std::thread::spawn(|| probe("other")).join().unwrap();
        probe("capture");
    });
    let texts = capture.texts();
    // Only this thread's event: the other thread still records nothing.
    assert_eq!(texts.len(), 1, "{texts:?}");
    assert!(texts[0].contains("from=capture"), "{texts:?}");
}
