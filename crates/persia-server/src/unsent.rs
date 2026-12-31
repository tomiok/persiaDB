//! The responses that are not sent yet (SPEC §12.2 "Load limits"; ROADMAP 13.0.47; ADR-0079 item 16).
//!
//! A response leaves the service whole: the transport takes its bytes at once and keeps them until the client's windows and
//! its socket have room. So the end of the call, and the end of the body, say nothing of what the server still holds.
//! [`Answer`] is the body of every call's response. The bytes it hands out own a share of a [`Held`], which has the
//! call's place among `--max-concurrent-requests`: the place goes back when the transport lets the last of them
//! go: written to the connection, or dropped with its stream or its connection. "Written" is into the connection's own
//! buffers for a last frame under 256 bytes (h2 copies it) and over TLS (up to 64 KiB of records): that tail is not held.
//!
//! [`Unsent`] is the list of one connection's responses that are held so, each with the time it must be sent by. The
//! connection asks it at every read and write (`incoming`), and ends when one is late: a client that reads nothing would
//! otherwise keep the places for as long as it lives.

use std::collections::BTreeMap;
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::task::{Context, Poll, ready};

use http_body::{Body, Frame, SizeHint};
use tokio::sync::OwnedSemaphorePermit;
use tokio::time::Instant;
use tonic::codegen::Bytes;

/// The responses of one connection that are not sent yet, by the order in which they were answered.
#[derive(Debug, Default)]
pub(crate) struct Unsent(Mutex<Table>);

#[derive(Debug, Default)]
struct Table {
    next: u64,
    due: BTreeMap<u64, Instant>,
}

impl Unsent {
    /// When the first of them must be sent by. They are answered in order and all have the same time, so the oldest is
    /// the first.
    pub(crate) fn due(&self) -> Option<Instant> {
        self.table().due.first_key_value().map(|(_, due)| *due)
    }

    /// Adds a response that must be sent by `due`: its number, to take it off with.
    fn add(&self, due: Instant) -> u64 {
        let mut table = self.table();
        let number = table.next;
        // 2^64 responses do not happen.
        table.next = number.wrapping_add(1);
        table.due.insert(number, due);
        number
    }

    /// The table. Nothing panics while it is held, and it is whole between any two of its changes.
    fn table(&self) -> MutexGuard<'_, Table> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// What a response holds until it is sent: its call's place, and its line in its connection's list.
#[derive(Debug)]
pub(crate) struct Held {
    /// Given back when this is dropped.
    _place: OwnedSemaphorePermit,
    /// None for a call with no connection to end, or on a server with no request timeout.
    line: Option<(Arc<Unsent>, u64)>,
}

impl Held {
    /// The place of a call that answers now. `late` is the list of its connection, and when the response is late.
    pub(crate) fn new(place: OwnedSemaphorePermit, late: Option<(Arc<Unsent>, Instant)>) -> Self {
        Self {
            _place: place,
            line: late.map(|(unsent, due)| {
                let number = unsent.add(due);
                (unsent, number)
            }),
        }
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        if let Some((unsent, number)) = &self.line {
            unsent.table().due.remove(number);
        }
    }
}

/// A piece of a response, and its share of what the response holds.
struct Piece {
    bytes: Bytes,
    _held: Arc<Held>,
}

impl AsRef<[u8]> for Piece {
    fn as_ref(&self) -> &[u8] {
        &self.bytes
    }
}

/// The body of a response: `B`, whose bytes keep the call's place until they are sent. The default one, of an answer
/// to what had no place, is empty and holds nothing.
#[derive(Debug, Default)]
pub(crate) struct Answer<B> {
    body: B,
    held: Option<Arc<Held>>,
}

impl<B: Body> Answer<B> {
    /// `body`, which keeps `held`. An empty one, a refusal's, has nothing to send but its headers and gives it back
    /// at once: a client that reads the refusal finds the place free.
    pub(crate) fn holding(body: B, held: Held) -> Self {
        let held = (!body.is_end_stream()).then(|| Arc::new(held));
        Self { body, held }
    }
}

impl<B: Body<Data = Bytes> + Unpin> Body for Answer<B> {
    type Data = Bytes;
    type Error = B::Error;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, B::Error>>> {
        let frame = ready!(Pin::new(&mut self.body).poll_frame(cx));
        Poll::Ready(match (frame, &self.held) {
            (Some(Ok(frame)), Some(held)) if frame.is_data() => Some(Ok(frame.map_data(|bytes| {
                Bytes::from_owner(Piece {
                    bytes,
                    _held: Arc::clone(held),
                })
            }))),
            (frame, _) => {
                // The trailers, or the end: what is left to send holds its own share. Let go before the trailers are
                // on their way, since a client that has read them may call again at once.
                self.held = None;
                frame
            }
        })
    }

    fn is_end_stream(&self) -> bool {
        self.body.is_end_stream()
    }

    fn size_hint(&self) -> SizeHint {
        self.body.size_hint()
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)] // Tests: inputs are fixed.

    use std::collections::VecDeque;
    use std::convert::Infallible;
    use std::task::Waker;
    use std::time::Duration;

    use tokio::sync::Semaphore;
    use tonic::codegen::http::HeaderMap;

    use super::*;

    /// A body of these frames.
    #[derive(Default)]
    struct Frames(VecDeque<Frame<Bytes>>);

    impl Body for Frames {
        type Data = Bytes;
        type Error = Infallible;

        fn poll_frame(
            mut self: Pin<&mut Self>,
            _: &mut Context<'_>,
        ) -> Poll<Option<Result<Frame<Bytes>, Infallible>>> {
            Poll::Ready(self.0.pop_front().map(Ok))
        }

        fn is_end_stream(&self) -> bool {
            self.0.is_empty()
        }
    }

    fn data(text: &'static str) -> Frame<Bytes> {
        Frame::data(Bytes::from_static(text.as_bytes()))
    }

    fn next(answer: &mut Answer<Frames>) -> Option<Frame<Bytes>> {
        let mut cx = Context::from_waker(Waker::noop());
        match Pin::new(answer).poll_frame(&mut cx) {
            Poll::Ready(frame) => frame.map(Result::unwrap),
            Poll::Pending => panic!("a frame is ready"),
        }
    }

    fn place(gate: &Arc<Semaphore>) -> OwnedSemaphorePermit {
        Arc::clone(gate).try_acquire_owned().unwrap()
    }

    /// The bytes are the body's, and the place is held by the ones that are not dropped yet, whatever became of the
    /// body and in whatever order they go.
    #[test]
    fn the_place_goes_back_with_the_last_piece() {
        let gate = Arc::new(Semaphore::new(1));
        let unsent = Arc::new(Unsent::default());
        let due = Instant::now() + Duration::from_secs(9);
        let held = Held::new(place(&gate), Some((Arc::clone(&unsent), due)));
        let frames = [data("one"), data("two"), Frame::trailers(HeaderMap::new())];
        let mut answer = Answer::holding(Frames(frames.into()), held);
        let first = next(&mut answer).unwrap().into_data().unwrap();
        let second = next(&mut answer).unwrap().into_data().unwrap();
        assert_eq!((&first[..], &second[..]), (&b"one"[..], &b"two"[..]));
        assert!(next(&mut answer).unwrap().is_trailers());
        assert!(next(&mut answer).is_none());
        drop((answer, first));
        assert_eq!((gate.available_permits(), unsent.due()), (0, Some(due)));
        // A part of a piece is a share too: the transport cuts a piece into frames.
        let part = second.slice(1..);
        drop(second);
        assert_eq!(gate.available_permits(), 0);
        drop(part);
        assert_eq!((gate.available_permits(), unsent.due()), (1, None));
    }

    /// Once its bytes are gone the trailers find the place free, before the body is dropped: a client that read them
    /// calls again at once.
    #[test]
    fn the_trailers_hold_nothing() {
        let gate = Arc::new(Semaphore::new(1));
        let frames = [data("one"), Frame::trailers(HeaderMap::new())];
        let mut answer = Answer::holding(Frames(frames.into()), Held::new(place(&gate), None));
        assert_eq!(gate.available_permits(), 0);
        drop(next(&mut answer));
        assert_eq!(gate.available_permits(), 0, "more may follow");
        let trailers = next(&mut answer).unwrap();
        assert_eq!(gate.available_permits(), 1);
        drop((trailers, answer));
        assert_eq!(gate.available_permits(), 1);
    }

    /// An answer with no body gives the place back before it is sent, and one that was dropped unread at the drop.
    #[test]
    fn an_empty_answer_and_a_dropped_one_give_the_place_back() {
        let gate = Arc::new(Semaphore::new(1));
        let empty = Answer::holding(Frames::default(), Held::new(place(&gate), None));
        assert_eq!(gate.available_permits(), 1);
        assert!(empty.is_end_stream());
        let unread = Answer::holding(Frames([data("one")].into()), Held::new(place(&gate), None));
        assert_eq!(gate.available_permits(), 0);
        drop(unread);
        assert_eq!(gate.available_permits(), 1);
    }

    /// The first that was answered is the first that is due, and the next one once it has gone.
    #[test]
    fn the_oldest_answer_is_due_first() {
        let gate = Arc::new(Semaphore::new(3));
        let unsent = Arc::new(Unsent::default());
        let at = |seconds| Instant::now() + Duration::from_secs(seconds);
        let (first, second, third) = (at(1), at(2), at(3));
        let held = |due| Held::new(place(&gate), Some((Arc::clone(&unsent), due)));
        let (one, two, three) = (held(first), held(second), held(third));
        assert_eq!(unsent.due(), Some(first));
        drop(two);
        assert_eq!(unsent.due(), Some(first));
        drop(one);
        assert_eq!(unsent.due(), Some(third));
        drop(three);
        assert_eq!(unsent.due(), None);
    }
}
