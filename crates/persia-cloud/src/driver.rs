//! The store's own I/O thread (ADR-0078 decision 4): a tokio `current_thread` runtime built, driven and dropped only
//! there, so no caller ever owns, runs or drops a runtime (tokio panics when one is dropped on another runtime's
//! worker, and a store can be dropped anywhere).

use std::future::Future;
use std::io;
use std::sync::{Mutex, mpsc};
use std::thread::{self, JoinHandle, ThreadId};
use std::time::Duration;

use tokio::runtime::Handle;
use tokio::sync::oneshot;

/// How long `Drop` waits for the thread before leaving it to end alone (ADR-0064 item 6's bound).
const DROP_WAIT: Duration = Duration::from_secs(5);
/// How long the thread gives the runtime's blocking pool (name resolution) to finish at shutdown.
const SHUTDOWN_WAIT: Duration = Duration::from_secs(1);
/// The blocking pool runs only name resolution.
const BLOCKING_THREADS: usize = 2;

/// Why a call could not run on the I/O thread.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub(crate) enum Stopped {
    /// The task ended without a result: the thread stopped (a close, a panic) or the task panicked.
    #[error(
        "the cloud I/O thread (persia-cloud-io) gave no result: it stopped, or the request panicked"
    )]
    NoResult,
    /// The store was opened in another process: a child after `fork` has no I/O thread.
    #[error(
        "the cloud store was opened in process {opened}, not in this one ({now}): a child after fork cannot use it"
    )]
    Forked {
        /// The process that opened the store.
        opened: u32,
        /// This process.
        now: u32,
    },
    /// The call was made on the I/O thread itself, where waiting for it would never end.
    #[error("a cloud store was called from its own I/O thread")]
    Reentrant,
}

impl From<Stopped> for io::Error {
    fn from(stopped: Stopped) -> Self {
        io::Error::other(stopped)
    }
}

/// The I/O thread of one store, and the handle that queues work to it.
#[derive(Debug)]
pub(crate) struct Driver {
    handle: Handle,
    thread_id: ThreadId,
    pid: u32,
    stop: Option<oneshot::Sender<()>>,
    // Behind a mutex only so the driver is `Sync`: read once, by `Drop`, through `get_mut`.
    done: Mutex<mpsc::Receiver<()>>,
    thread: Option<JoinHandle<()>>,
}

impl Driver {
    /// Starts the thread and its runtime.
    ///
    /// # Errors
    /// The OS refused the thread, or the runtime could not be built (its I/O driver).
    pub(crate) fn start() -> io::Result<Self> {
        let (ready_tx, ready_rx) = mpsc::sync_channel::<io::Result<Handle>>(1);
        let (stop_tx, stop_rx) = oneshot::channel::<()>();
        let (done_tx, done_rx) = mpsc::sync_channel::<()>(1);
        let thread = thread::Builder::new()
            .name("persia-cloud-io".to_owned())
            .spawn(move || run(&ready_tx, stop_rx, &done_tx))?;
        let thread_id = thread.thread().id();
        let handle = match ready_rx.recv() {
            Ok(Ok(handle)) => handle,
            Ok(Err(err)) => {
                join_quietly(thread);
                return Err(err);
            }
            Err(mpsc::RecvError) => {
                join_quietly(thread);
                return Err(io::Error::other(Stopped::NoResult));
            }
        };
        Ok(Self {
            handle,
            thread_id,
            pid: std::process::id(),
            stop: Some(stop_tx),
            done: Mutex::new(done_rx),
            thread: Some(thread),
        })
    }

    /// Runs `future` on the I/O thread and waits for its output on the caller's thread, which never runs the runtime
    /// itself (no `block_on`), so a call from inside another runtime's task blocks that thread but cannot panic.
    ///
    /// # Errors
    /// [`Stopped`]: the thread has stopped, the task panicked, the store was opened before a `fork`, or the call
    /// was made on the I/O thread.
    pub(crate) fn run<T, F>(&self, future: F) -> Result<T, Stopped>
    where
        T: Send + 'static,
        F: Future<Output = T> + Send + 'static,
    {
        let now = std::process::id();
        if now != self.pid {
            return Err(Stopped::Forked {
                opened: self.pid,
                now,
            });
        }
        if thread::current().id() == self.thread_id {
            return Err(Stopped::Reentrant);
        }
        let (tx, rx) = mpsc::sync_channel::<T>(1);
        // On a stopped runtime the task is dropped unrun, and with it `tx`: `recv` then fails at once.
        drop(self.handle.spawn(async move {
            let output = future.await;
            if tx.send(output).is_err() {
                // The caller is gone (it cannot be: it waits below); nothing to deliver to.
            }
        }));
        rx.recv().map_err(|mpsc::RecvError| Stopped::NoResult)
    }
}

/// The thread's body: build the runtime, hand out its handle, drive it until told to stop, then drop it here.
fn run(
    ready: &mpsc::SyncSender<io::Result<Handle>>,
    stop: oneshot::Receiver<()>,
    done: &mpsc::SyncSender<()>,
) {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_io()
        .enable_time()
        .max_blocking_threads(BLOCKING_THREADS)
        .thread_name("persia-cloud-blocking")
        .build();
    let runtime = match runtime {
        Ok(runtime) => runtime,
        Err(err) => {
            if ready.send(Err(err)).is_err() {
                // `start` is gone; nobody to tell.
            }
            return;
        }
    };
    if ready.send(Ok(runtime.handle().clone())).is_err() {
        return;
    }
    // A dropped sender (the store dropped without a stop, which `Drop` never does) stops the thread too.
    runtime.block_on(async {
        if stop.await.is_err() {
            // The sender is gone: stop as well.
        }
    });
    // Dropped here, on the thread that drove it, outside any runtime: tasks still queued are dropped, and with them
    // their senders, so their callers' `recv` fails instead of waiting.
    runtime.shutdown_timeout(SHUTDOWN_WAIT);
    if done.send(()).is_err() {
        // `Drop` stopped waiting (past its bound) and is gone.
    }
}

fn join_quietly(thread: JoinHandle<()>) {
    if thread.join().is_err() {
        tracing::error!("the cloud I/O thread (persia-cloud-io) panicked");
    }
}

impl Drop for Driver {
    /// Stops the thread and waits for it up to 5 s, then joins it; past the bound it is left to end alone and an error
    /// is logged. Never panics. In a child after `fork` it returns at once and touches nothing of the parent's thread.
    fn drop(&mut self) {
        if std::process::id() != self.pid {
            // A child after `fork`: the thread exists only in the parent, so nothing here can stop or join it, and a
            // stop would wake the parent's runtime through the descriptors the child shares. Leave it all as is.
            // Dropping the stop sender would wake that runtime the same way, and dropping the join handle would detach
            // a thread this process does not have: both are forgotten.
            std::mem::forget(self.stop.take());
            std::mem::forget(self.thread.take());
            return;
        }
        if let Some(stop) = self.stop.take()
            && stop.send(()).is_err()
        {
            // The thread already ended (a panic); the join below reports it.
        }
        let Some(thread) = self.thread.take() else {
            return;
        };
        if thread::current().id() == self.thread_id {
            // Dropped on its own thread (from inside a task): it cannot join itself; it ends once this task returns.
            return;
        }
        let done = self
            .done
            .get_mut()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        match done.recv_timeout(DROP_WAIT) {
            Ok(()) | Err(mpsc::RecvTimeoutError::Disconnected) => join_quietly(thread),
            Err(mpsc::RecvTimeoutError::Timeout) => tracing::error!(
                "the cloud I/O thread (persia-cloud-io) did not stop within {DROP_WAIT:?}; it is left to end alone"
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_call_runs_on_the_io_thread_and_returns_its_output() {
        let driver = Driver::start().unwrap();
        let name = driver
            .run(async { thread::current().name().map(str::to_owned) })
            .unwrap();
        assert_eq!(name.as_deref(), Some("persia-cloud-io"));
        assert_eq!(driver.run(async { 6 * 7 }).unwrap(), 42);
    }

    #[test]
    fn timers_run_without_a_caller_driving_them() {
        let driver = Driver::start().unwrap();
        let slept = driver.run(async {
            tokio::time::sleep(Duration::from_millis(1)).await;
            "slept"
        });
        assert_eq!(slept.unwrap(), "slept");
    }

    #[test]
    fn a_panicking_task_is_an_error_and_the_thread_keeps_serving() {
        let driver = Driver::start().unwrap();
        let out: Result<(), Stopped> = driver.run(async { panic!("boom") });
        assert_eq!(out, Err(Stopped::NoResult));
        assert_eq!(driver.run(async { 1 }).unwrap(), 1);
    }

    #[test]
    fn a_stopped_thread_fails_calls_at_once() {
        let mut driver = Driver::start().unwrap();
        driver.stop.take().unwrap().send(()).unwrap();
        driver
            .done
            .get_mut()
            .unwrap()
            .recv_timeout(DROP_WAIT)
            .unwrap();
        assert_eq!(driver.run(async { 1 }), Err(Stopped::NoResult));
    }

    #[test]
    fn a_store_used_in_another_process_fails() {
        let mut driver = Driver::start().unwrap();
        driver.pid = driver.pid.wrapping_add(1);
        assert!(matches!(
            driver.run(async { 1 }),
            Err(Stopped::Forked { .. })
        ));
    }

    #[test]
    fn a_call_from_the_io_thread_itself_fails_instead_of_waiting_for_ever() {
        let driver = std::sync::Arc::new(Driver::start().unwrap());
        let inner = std::sync::Arc::clone(&driver);
        // The task runs on the I/O thread and calls back into the store: refused, not a deadlock.
        let out = driver.run(async move { inner.run(async { 1 }) }).unwrap();
        assert_eq!(out, Err(Stopped::Reentrant));
    }

    #[test]
    fn a_call_from_inside_another_runtime_does_not_panic() {
        let driver = Driver::start().unwrap();
        let other = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        // `block_on` here is the test's runtime, standing in for an application's: the store's call inside it only
        // blocks this thread, and dropping the store there (its only owner) drops no runtime inside it.
        let out = other.block_on(async move {
            let out = driver.run(async { 5 });
            drop(driver);
            out
        });
        assert_eq!(out, Ok(5));
    }

    #[test]
    fn a_driver_dropped_on_its_own_thread_lets_the_thread_end() {
        let mut driver = Driver::start().unwrap();
        let (_, unused) = mpsc::sync_channel(1);
        let done = std::mem::replace(driver.done.get_mut().unwrap(), unused);
        let handle = driver.handle.clone();
        // The last owner drops it from a task on the I/O thread: no join of itself, and the thread still ends.
        drop(handle.spawn(async move { drop(driver) }));
        done.recv_timeout(DROP_WAIT).unwrap();
    }

    #[test]
    fn a_driver_dropped_in_a_forked_child_leaves_the_parents_thread_alone() {
        let mut driver = Driver::start().unwrap();
        let handle = driver.handle.clone();
        driver.pid = driver.pid.wrapping_add(1);
        let start = std::time::Instant::now();
        drop(driver);
        assert!(start.elapsed() < DROP_WAIT, "{:?}", start.elapsed());
        // No stop was sent: the "parent's" runtime still runs tasks (this test's thread is left running).
        let (tx, rx) = mpsc::sync_channel(1);
        drop(handle.spawn(async move { tx.send(1) }));
        assert_eq!(rx.recv_timeout(DROP_WAIT), Ok(1));
    }

    #[test]
    fn a_stop_ends_the_thread_which_drop_then_joins() {
        let mut driver = Driver::start().unwrap();
        assert_eq!(driver.run(async { 1 }).unwrap(), 1);
        // What `Drop` does, step by step: the stop ends the thread, which says so, and the join returns.
        let thread = driver.thread.take().unwrap();
        driver.stop.take().unwrap().send(()).unwrap();
        driver
            .done
            .get_mut()
            .unwrap()
            .recv_timeout(DROP_WAIT)
            .unwrap();
        thread.join().unwrap();
        // A driver whose thread was taken drops without waiting.
        drop(driver);
        // And a whole one drops, joining its thread, without a hang.
        drop(Driver::start().unwrap());
    }
}
