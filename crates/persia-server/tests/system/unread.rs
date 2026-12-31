//! Responses that nobody reads, on the binary (SPEC §12.2 "Load limits"; ROADMAP 13.0.47; ADR-0079 item 16): a call
//! keeps its place among `--max-concurrent-requests` until its response is sent, and a connection whose peer has not
//! read one within `--request-timeout` is ended.
//!
//! The response is a blob of 4 MiB: far over the flow-control window of a peer that never widens it (65 535 bytes), and
//! over that and what the two sockets buffer. The generated client reads whatever it asked for, so the peers are raw.

use super::in_flight::started_with;
use super::peer::{Peer, get_blob_request, prefixed};
use super::support::tls;
use super::*;

const MIB: usize = 1 << 20;

/// A server at a limit of one call with these flags more, over TLS or not, and a blob of 4 MiB in it.
struct Small {
    server: Server,
    runtime: support::Runtime,
    /// A client on a connection of its own.
    other: Client,
    tls: bool,
    blob: proto::BlobRef,
    context: String,
    _dir: tempfile::TempDir,
}

impl Small {
    fn start(tls: bool, more: &[&str], what: &str) -> Self {
        let context = format!("{what}, {}", if tls { "TLS" } else { "cleartext" });
        let dir = tempfile::tempdir().unwrap();
        let (cert, key) = (
            tls::fixture_path(tls::SERVER.0),
            tls::fixture_path(tls::SERVER.1),
        );
        let mut flags = vec!["--max-concurrent-requests", "1"];
        if tls {
            flags.extend(["--tls-cert", cert.to_str().unwrap()]);
            flags.extend(["--tls-key", key.to_str().unwrap()]);
        }
        flags.extend(more);
        let server = started_with(&dir.path().join("app.persia"), &flags, &context);
        let runtime = support::Runtime::new();
        let mut other = if tls {
            tls::client(&runtime, server.addr)
        } else {
            runtime.client(server.addr)
        };
        let data = drawn_bytes(&mut Rng::new(seed(), 0x4700_0000), 4 * MIB);
        let stored = runtime
            .within(LIMIT, other.put_blob(blob_of(data.clone())))
            .unwrap();
        let blob = stored_reference(stored.into_inner(), &data, &context);
        Self {
            server,
            runtime,
            other,
            tls,
            blob,
            context,
            _dir: dir,
        }
    }

    fn peer(&self) -> Peer {
        if self.tls {
            let by = tls::Peer {
                alpn: vec!["h2"],
                ..tls::Peer::default()
            };
            Peer::over_tls(self.server.addr, &by, &self.context)
        } else {
            Peer::connect(self.server.addr, &self.context)
        }
    }

    /// A `GetBlob` on `peer`, which may read as much of the answer as it asks for.
    fn ask(&self, peer: &mut Peer, widened: bool) -> u32 {
        let stream = peer.open("GetBlob", None);
        if widened {
            peer.widen(stream, 8 << 20);
        }
        peer.send(stream, &prefixed(&get_blob_request(&self.blob)), true);
        stream
    }

    /// A `GetBlob` on a new peer that reads one window of the answer and stops: the peer, the call's stream, and a
    /// time before the call.
    fn deaf(&self) -> (Peer, u32, Instant) {
        let mut peer = self.peer();
        let began = Instant::now();
        let stream = self.ask(&mut peer, false);
        peer.until_data(stream, 65_535);
        (peer, stream, began)
    }

    /// The next call of another client is refused, since the one place is held.
    #[track_caller]
    fn assert_held(&mut self) {
        let refused = self.runtime.within(LIMIT, self.other.stats(empty())).err();
        let code = refused.as_ref().and_then(|status| error_code(status));
        assert_eq!(
            code,
            Some("PERSIA_TRANSIENT"),
            "{}: {refused:?}",
            self.context
        );
    }

    /// The next call of another client is served, as soon as the server has seen what `peer` did: at most `wait` after
    /// it, which is far less than the request timeout.
    #[track_caller]
    fn assert_free_within(&mut self, wait: Duration, what: &str) {
        let began = Instant::now();
        while let Err(status) = self.runtime.within(LIMIT, self.other.stats(empty())) {
            let waited = began.elapsed();
            assert!(
                waited < wait && error_code(&status) == Some("PERSIA_TRANSIENT"),
                "{}: {what}: not served after {waited:?}: {status:?}",
                self.context
            );
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// Stops the server once its last client is gone: nothing drives this one's connection any more.
    fn stop(self) {
        drop((self.other, self.runtime));
        self.server.stop_cleanly(&self.context);
    }
}

fn empty() -> proto::StatsRequest {
    proto::StatsRequest {}
}

/// The [T] of ROADMAP 13.0.47: "A client that does not read its response holds a place, and is cut after a stated
/// time". `--max-concurrent-requests 1 --request-timeout 2`: every call of another client is refused while the
/// response is unread, the connection is ended about two seconds after the answer, and then the other client is
/// served. A connection that read its response before is not ended by that time, and serves again after it.
///
/// Real time, by design: the clock starts before the call, so a cut cannot seem to come early; 15 s is the ceiling for a
/// loaded machine.
#[test]
fn an_unread_response_keeps_its_place_and_its_connection_is_ended_at_the_request_timeout() {
    let timeout = Duration::from_secs(2);
    std::thread::scope(|scope| {
        for tls in [false, true] {
            scope.spawn(move || {
                let mut small = Small::start(tls, &["--request-timeout", "2"], "unread");
                let mut reader = small.peer();
                let read = small.ask(&mut reader, true);
                let context = small.context.clone();
                assert_eq!(reader.answer(read).status(&context).code(), Code::Ok);

                let (mut deaf, stream, began) = small.deaf();
                let mut refused = 0;
                while began.elapsed() < timeout / 2 {
                    small.assert_held();
                    refused += 1;
                }
                assert!(
                    refused > 0,
                    "{context}: a second passed before the first call"
                );
                assert!(!deaf.has_answered(stream), "{context}");
                let how = deaf.until_closed();
                let took = began.elapsed();
                assert!(
                    (timeout..Duration::from_secs(15)).contains(&took),
                    "{context}: ended by {how} after {took:?}"
                );
                small.assert_free_within(LIMIT, "after the cut");

                let again = small.ask(&mut reader, true);
                assert_eq!(reader.answer(again).status(&context).code(), Code::Ok);
                drop(reader);
                small.stop();
            });
        }
    });
}

/// A response that its client gives up, or whose connection ends, gives the place back then, and one that was read does
/// too: none waits for the request timeout, 300 s here. The client that gave a call up keeps its connection.
#[test]
fn a_place_comes_back_when_the_response_is_read_given_up_or_lost() {
    for tls in [false, true] {
        let mut small = Small::start(tls, &[], "given up");
        let context = small.context.clone();

        let (mut peer, stream, _) = small.deaf();
        small.assert_held();
        peer.cancel(stream);
        small.assert_free_within(LIMIT, "given up");

        // The same connection, whose own window the first response took: it is widened, and the answer read.
        let stream = small.ask(&mut peer, true);
        assert_eq!(peer.answer(stream).status(&context).code(), Code::Ok);
        // Whoever read a response to its end finds the place free, at once.
        let next = peer.call("Stats", None, &prefixed(&[])).status(&context);
        assert_eq!(next.code(), Code::Ok, "{context}: {next:?}");
        drop(peer);

        let (peer, _, _) = small.deaf();
        small.assert_held();
        drop(peer);
        small.assert_free_within(LIMIT, "its connection is lost");
        small.stop();
    }
}
