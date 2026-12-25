//! The log, as the unit tests see it: one capturing subscriber for the test process.
//!
//! It is the process's global default, not a scoped one. `tracing` caches for each callsite whether anyone is
//! interested, and decides it from the thread that reaches the callsite first, so a subscriber scoped to one test's
//! thread would miss an event whose callsite another test reached before it. A test selects its own lines by a
//! text no other test logs: its request id.
//!
//! One window is left while the default is being installed: a callsite another thread reaches for the first time
//! between the two steps of `set_global_default` is cached as of no interest. So every [`capture`] rebuilds the
//! cache after the default is there, which repairs it before the calling test logs.

use std::io;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

static LOG: Mutex<Vec<u8>> = Mutex::new(Vec::new());

struct Capture;

impl io::Write for Capture {
    /// One event is one write, so lines of different threads do not mix.
    fn write(&mut self, line: &[u8]) -> io::Result<usize> {
        LOG.lock()
            .unwrap_or_else(PoisonError::into_inner)
            .extend_from_slice(line);
        Ok(line.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Starts the capture, once for the process. Call it before the code whose log lines a test reads.
pub(crate) fn capture() {
    static STARTED: OnceLock<()> = OnceLock::new();
    STARTED.get_or_init(|| {
        let subscriber = tracing_subscriber::fmt()
            .with_max_level(tracing::Level::DEBUG)
            .with_ansi(false)
            .with_writer(|| Capture)
            .finish();
        tracing::subscriber::set_global_default(subscriber).unwrap();
    });
    tracing::callsite::rebuild_interest_cache();
}

/// The captured lines that hold `text`.
pub(crate) fn lines(text: &str) -> Vec<String> {
    let log = LOG.lock().unwrap_or_else(PoisonError::into_inner);
    String::from_utf8_lossy(&log)
        .lines()
        .filter(|line| line.contains(text))
        .map(str::to_owned)
        .collect()
}

/// What `run` logs on this thread when only errors are logged, as under `--log-level error`, beside what it
/// returns. The capture above stays the process's default, so no callsite is ever without a subscriber.
pub(crate) fn at_error_level<T>(run: impl FnOnce() -> T) -> (T, String) {
    #[derive(Clone, Default)]
    struct Local(Arc<Mutex<Vec<u8>>>);

    impl io::Write for Local {
        fn write(&mut self, line: &[u8]) -> io::Result<usize> {
            self.0
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .extend_from_slice(line);
            Ok(line.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    capture();
    let local = Local::default();
    let writer = local.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::ERROR)
        .with_ansi(false)
        .with_writer(move || writer.clone())
        .finish();
    let returned = tracing::subscriber::with_default(subscriber, run);
    let log = local.0.lock().unwrap_or_else(PoisonError::into_inner);
    (returned, String::from_utf8_lossy(&log).into_owned())
}
