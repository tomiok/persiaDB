//! A held pool thread, as the unit tests need one: a job that waits inside the database's pool until the test
//! releases it, so that what is queued behind it runs afterwards in the order it was queued, and a wait for a
//! future that no runtime drives.
//!
//! [`Held`] is the reader of `tests/grpc.rs`, copied: the tests under `src` cannot reach `tests/`.

use std::future::Future;
use std::io;
use std::pin::pin;
use std::sync::{Arc, mpsc};
use std::task::{Context, Poll, Wake, Waker};
use std::thread::Thread;
use std::time::{Duration, Instant};

use persia::{AsyncCollection, BlobRef, Document, JobFuture, PutBlobOptions};

/// How long a wait may take. Only a failure takes this long.
pub(crate) const LIMIT: Duration = Duration::from_secs(60);

/// A reader that tells when its first read starts and then waits to be released: it holds the job that reads it.
struct Held {
    started: Option<mpsc::Sender<()>>,
    released: mpsc::Receiver<()>,
}

impl io::Read for Held {
    fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
        if let Some(started) = self.started.take() {
            started.send(()).ok();
            self.released.recv().ok();
        }
        Ok(0)
    }
}

/// A pool thread held by a job, until [`Hold::release`]. On a pool of one thread, every job queued meanwhile waits
/// behind it.
pub(crate) struct Hold {
    release: mpsc::Sender<()>,
    job: JobFuture<BlobRef>,
}

impl Hold {
    /// Puts the document `held` into `collection` with a blob whose reader waits, and returns once a pool thread
    /// is reading it.
    pub(crate) fn start(collection: &AsyncCollection) -> Self {
        let (started, reading) = mpsc::channel();
        let (release, released) = mpsc::channel();
        let reader = Held {
            started: Some(started),
            released,
        };
        let job = collection.put_with_blob(Document::new("held"), reader, PutBlobOptions::new());
        reading.recv_timeout(LIMIT).unwrap();
        Self { release, job }
    }

    /// Lets the held job go on, and returns its future: the put ends like any other.
    pub(crate) fn release(self) -> JobFuture<BlobRef> {
        self.release.send(()).unwrap();
        self.job
    }
}

/// Wakes the thread that polls.
struct Unpark(Thread);

impl Wake for Unpark {
    fn wake(self: Arc<Self>) {
        self.0.unpark();
    }
}

/// Runs `future` to its end on this thread, with no runtime: the thread parks while the future is pending. A wait
/// past [`LIMIT`] fails the test that waits, at the line that waited, instead of hanging the test binary.
#[track_caller]
pub(crate) fn within<F: Future>(future: F) -> F::Output {
    let waker = Waker::from(Arc::new(Unpark(std::thread::current())));
    let mut cx = Context::from_waker(&waker);
    let mut future = pin!(future);
    let deadline = Instant::now() + LIMIT;
    loop {
        if let Poll::Ready(output) = future.as_mut().poll(&mut cx) {
            return output;
        }
        let left = deadline.saturating_duration_since(Instant::now());
        assert!(!left.is_zero(), "no answer within {LIMIT:?}");
        std::thread::park_timeout(left);
    }
}
