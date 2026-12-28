//! A connection that gives way to its calls after each read (SPEC §12.2 "Load"; ROADMAP 13.0.37).
//!
//! The transport charges a connection for every small DATA frame that no call has read yet, and ends the connection
//! past a budget (h2 0.4.21, `too_many_data_frames`). A call can only read a frame once its handler runs, and the
//! connection's task takes frames in for as long as its socket has bytes: measured with a client that sent 3 000
//! `Put` messages of one document each, the task took in some 2 300 frames, and ended the connection, before the
//! handler it had woken ran once. Reading the stream ahead in the handler (`service::Node::put_messages`) changes
//! nothing while the handler does not run.
//!
//! So after each read that brought bytes, the next read answers `Pending` once, with the task woken again: the task
//! goes to the back of the runtime's queue, and the handlers it woke run before it reads more. Both halves are
//! needed, measured on that stream: reading ahead alone was cut in 5 runs of 5, giving way alone in 2 of 2, and the
//! two together put every document in 5 of 5. Why the handler does not run earlier by itself was not established
//! (the worker's slot for the task woken last, which no other worker steals from, is the candidate).
//!
//! The cost is one more poll of the connection's task for each read of its socket.

use std::io;
use std::pin::Pin;
use std::task::{Context, Poll};

use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tonic::transport::server::Connected;

/// A connection whose reads give way: see the module.
pub(crate) struct GivingWay<T> {
    io: T,
    /// Whether the last read brought bytes and the task has not given way since.
    owes: bool,
}

impl<T> GivingWay<T> {
    pub(crate) const fn new(io: T) -> Self {
        Self { io, owes: false }
    }
}

impl<T: Connected> Connected for GivingWay<T> {
    type ConnectInfo = T::ConnectInfo;

    fn connect_info(&self) -> Self::ConnectInfo {
        self.io.connect_info()
    }
}

impl<T: AsyncRead + Unpin> AsyncRead for GivingWay<T> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        if self.owes {
            self.owes = false;
            // Woken at once: the task is run again after what is queued before it, and nothing waits on the socket.
            cx.waker().wake_by_ref();
            return Poll::Pending;
        }
        let before = buf.filled().len();
        let read = Pin::new(&mut self.io).poll_read(cx, buf);
        // Not after the end of the stream or a failure: nothing was taken in that a call could read.
        self.owes = matches!(read, Poll::Ready(Ok(()))) && buf.filled().len() > before;
        read
    }
}

impl<T: AsyncWrite + Unpin> AsyncWrite for GivingWay<T> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.io).poll_write(cx, buf)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.io).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.io).poll_shutdown(cx)
    }

    // The two below are not the trait's defaults: without them a response's parts would be written one by one.
    fn poll_write_vectored(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bufs: &[io::IoSlice<'_>],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.io).poll_write_vectored(cx, bufs)
    }

    fn is_write_vectored(&self) -> bool {
        self.io.is_write_vectored()
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::task::Wake;

    use super::*;

    /// A socket by hand: each read gives the next of `reads` (one byte, the stream's end, or "no bytes yet"), and
    /// it says whether it writes vectored.
    struct Socket {
        reads: Vec<Step>,
        vectored: AtomicUsize,
    }

    #[derive(Clone, Copy)]
    enum Step {
        Byte,
        End,
        Wait,
    }

    impl Socket {
        fn of(reads: &[Step]) -> GivingWay<Self> {
            let mut reads = reads.to_vec();
            reads.reverse();
            GivingWay::new(Self {
                reads,
                vectored: AtomicUsize::new(0),
            })
        }
    }

    impl AsyncRead for Socket {
        fn poll_read(
            mut self: Pin<&mut Self>,
            _: &mut Context<'_>,
            buf: &mut ReadBuf<'_>,
        ) -> Poll<io::Result<()>> {
            match self.reads.pop() {
                Some(Step::Byte) => {
                    buf.put_slice(b"x");
                    Poll::Ready(Ok(()))
                }
                Some(Step::End) | None => Poll::Ready(Ok(())),
                Some(Step::Wait) => Poll::Pending,
            }
        }
    }

    impl AsyncWrite for Socket {
        fn poll_write(
            self: Pin<&mut Self>,
            _: &mut Context<'_>,
            buf: &[u8],
        ) -> Poll<io::Result<usize>> {
            Poll::Ready(Ok(buf.len()))
        }

        fn poll_flush(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
            Poll::Ready(Ok(()))
        }

        fn poll_shutdown(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
            Poll::Ready(Ok(()))
        }

        fn poll_write_vectored(
            self: Pin<&mut Self>,
            _: &mut Context<'_>,
            bufs: &[io::IoSlice<'_>],
        ) -> Poll<io::Result<usize>> {
            self.vectored.fetch_add(1, Ordering::SeqCst);
            Poll::Ready(Ok(bufs.iter().map(|buf| buf.len()).sum()))
        }

        fn is_write_vectored(&self) -> bool {
            true
        }
    }

    /// Counts how often the task was woken.
    #[derive(Default)]
    struct Wakes(AtomicUsize);

    impl Wake for Wakes {
        fn wake(self: Arc<Self>) {
            self.0.fetch_add(1, Ordering::SeqCst);
        }
    }

    /// One read of `io`: the bytes it brought, or `None` for `Pending`; and the wakes it made.
    fn read<T: AsyncRead + Unpin>(io: &mut T) -> (Option<usize>, usize) {
        let count = Arc::new(Wakes::default());
        let waker = Arc::clone(&count).into();
        let mut cx = Context::from_waker(&waker);
        let mut space = [0_u8; 8];
        let mut buf = ReadBuf::new(&mut space);
        let brought = match Pin::new(io).poll_read(&mut cx, &mut buf) {
            Poll::Ready(read) => {
                read.unwrap();
                Some(buf.filled().len())
            }
            Poll::Pending => None,
        };
        (brought, count.0.load(Ordering::SeqCst))
    }

    /// ROADMAP 13.0.37: after each read that brought bytes the next read is `Pending` once, with the task woken,
    /// and the read after it is the socket's again.
    #[test]
    fn a_read_that_brought_bytes_is_followed_by_one_pending_with_a_wake() {
        let mut io = Socket::of(&[Step::Byte, Step::Byte, Step::End]);
        assert_eq!(read(&mut io), (Some(1), 0));
        assert_eq!(read(&mut io), (None, 1), "gives way, woken");
        assert_eq!(read(&mut io), (Some(1), 0));
        assert_eq!(read(&mut io), (None, 1), "after every such read");
        assert_eq!(read(&mut io), (Some(0), 0), "the stream's end");
    }

    /// Only bytes are given way for: the stream's end and a socket with nothing yet are passed as they are, and the
    /// wrapper adds no wake to a `Pending` of the socket's own (a wake nothing follows would spin the task).
    #[test]
    fn a_read_that_brought_nothing_is_not_followed_by_a_pending() {
        let mut io = Socket::of(&[Step::Wait, Step::Wait, Step::End, Step::End]);
        assert_eq!(read(&mut io), (None, 0), "the socket's own Pending");
        assert_eq!(read(&mut io), (None, 0));
        assert_eq!(read(&mut io), (Some(0), 0));
        assert_eq!(read(&mut io), (Some(0), 0), "no Pending after an end");
    }

    /// A response's parts go out in one vectored write, as on the socket itself.
    #[test]
    fn writes_stay_vectored() {
        let mut io = Socket::of(&[]);
        assert!(io.is_write_vectored());
        let waker = Arc::new(Wakes::default()).into();
        let mut cx = Context::from_waker(&waker);
        let parts = [io::IoSlice::new(b"ab"), io::IoSlice::new(b"c")];
        let wrote = Pin::new(&mut io).poll_write_vectored(&mut cx, &parts);
        assert!(matches!(wrote, Poll::Ready(Ok(3))));
        assert_eq!(io.io.vectored.load(Ordering::SeqCst), 1);
    }
}
