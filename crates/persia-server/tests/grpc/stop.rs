//! The stop's bound, over the channel (SPEC §14; ROADMAP 13.0.20): when its timer starts. What the bound does to
//! the database is in the unit tests of `src/lib.rs`, which reach the node and can leave a peer that never ends.

use super::*;

/// The bound counts from the stop, not from the start of the serving: under a bound that passes at once, a server
/// that nobody told to stop goes on serving.
///
/// A zero bound is a timer of about a millisecond and orders nothing, so nothing is asserted after the stop but
/// that `serve` returns: with the client gone, the stop ends with or without its bound.
#[test]
fn the_bound_counts_from_the_stop() {
    let served = Served::start_bounded(OpenOptions::new(), Duration::ZERO);
    let mut client = served.client();
    let seq = served.stats(&mut client).manifest_seq;
    // A timer started with the serving would have passed long before these end, and closed the database.
    for round in 0..200 {
        assert_eq!(served.commit(&mut client), seq, "round {round}");
    }
    assert!(
        !served.serving.is_finished(),
        "the serving ended with no stop"
    );

    drop(client);
    served.stop();
}
