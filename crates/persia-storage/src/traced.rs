//! Tracing every storage call (SPEC §10.1 "Tracing", ROADMAP 12.1.5): [`TracedStorage`] wraps any [`Storage`] and
//! states each call as one `debug` event of target `persia_storage::traced`.
//!
//! An event holds the operation, the key or prefix, the range, the bytes read or written or the objects listed, the
//! outcome and the time the call took. A failed call is its error's kind and top-level message only, never the
//! error's causes: a backend's error can hold a request's URL or a credential, and a subscriber prints a recorded
//! error with its whole chain. Keys and prefixes are recorded (they name collections and blob ids), so a host that
//! must not log them filters this target out.

use core::fmt;
use core::ops::Range;
use core::time::Duration;
use std::sync::Arc;

use bytes::Bytes;
use persia_format::ByteSource;

use crate::error::{Error, Op, Result};
use crate::key::{Key, KeyPrefix};
use crate::meta::{Capabilities, ObjectMeta, ObjectVersion, PutOutcome};
use crate::retry::{Clock, SystemClock, millis};
use crate::storage::Storage;

/// A [`Storage`] that forwards every call, and the capabilities, unchanged to `inner` and states each call as one
/// `debug` event (target `persia_storage::traced`, message `storage request`; SPEC §10.1 "Tracing").
///
/// The event's fields: `op` (`get`, `get_range`, `put`, `put_if_absent`, `get_versioned`, `put_if_version`, `list`,
/// `delete`); `key`, or `prefix` for a `list`; `range_start` and `range_end` for a `get_range`; on success `bytes` (read or written) or `objects` (listed);
/// `outcome`, which is `ok` (`created` or `already_exists` for a `put_if_absent`) or the error's
/// [`ErrorKind`](crate::ErrorKind); on failure `error`, the error's top-level message without its causes; and
/// `elapsed_ms`, the time the call took on the wrapper's clock, read only while something listens to `debug`
/// events of this target. It starts no thread and keeps no state but its clock.
///
/// ```
/// use bytes::Bytes;
/// use persia_storage::{Key, MemoryStorage, Storage, TracedStorage};
///
/// let store = TracedStorage::new(MemoryStorage::new());
/// let key = Key::new("segments/c/1.seg")?;
/// store.put(&key, Bytes::from_static(b"hello"))?; // one event: op=put key=segments/c/1.seg bytes=5 outcome=ok
/// assert_eq!(store.get(&key)?, &b"hello"[..]);
/// assert_eq!(store.capabilities(), store.inner().capabilities());
/// # Ok::<(), persia_storage::Error>(())
/// ```
pub struct TracedStorage<S> {
    inner: S,
    clock: Arc<dyn Clock>,
}

impl<S> TracedStorage<S> {
    /// Wraps `inner`, timing calls on the [`SystemClock`].
    pub fn new(inner: S) -> Self {
        Self::with_clock(inner, Arc::new(SystemClock))
    }

    /// Wraps `inner`, timing calls on `clock`'s [`monotonic`](Clock::monotonic) time (a
    /// [`ManualClock`](crate::retry::ManualClock) in tests).
    pub fn with_clock(inner: S, clock: Arc<dyn Clock>) -> Self {
        Self { inner, clock }
    }

    /// The wrapped store.
    pub fn inner(&self) -> &S {
        &self.inner
    }

    /// The wrapped store, unwrapped.
    pub fn into_inner(self) -> S {
        self.inner
    }

    /// When the call starts, if anyone listens: otherwise the clock is not read, so an unobserved call costs one
    /// check of the subscriber's interest.
    fn start(&self) -> Option<Duration> {
        tracing::enabled!(tracing::Level::DEBUG).then(|| self.clock.monotonic())
    }

    fn report(&self, start: Option<Duration>, call: &Call<'_>) {
        // `saturating_sub`: a clock that broke its promise and went backward reads as an instant call.
        let elapsed_ms = start.map(|start| millis(self.clock.monotonic().saturating_sub(start)));
        let (key, prefix) = match call.subject {
            Subject::Key(key) => (Some(key.as_str()), None),
            Subject::Prefix(prefix) => (None, Some(prefix.as_str())),
        };
        let (outcome, error) = match call.outcome {
            Outcome::Ok(word) => (Shown::Word(word), None),
            // Display, not the error as a `dyn Error`: this crate's messages leave their causes to `source()`, and
            // a subscriber would print a recorded error's whole chain (ROADMAP 10.5.58).
            Outcome::Failed(err) => (Shown::Kind(err), Some(tracing::field::display(err))),
        };
        tracing::debug!(
            op = %call.op,
            key,
            prefix,
            range_start = call.range.map(|r| r.start),
            range_end = call.range.map(|r| r.end),
            bytes = call.bytes,
            objects = call.objects,
            outcome = %outcome,
            error,
            elapsed_ms,
            "storage request"
        );
    }
}

/// What a call is about.
#[derive(Clone, Copy)]
enum Subject<'a> {
    Key(&'a Key),
    Prefix(&'a KeyPrefix),
}

#[derive(Clone, Copy)]
enum Outcome<'a> {
    Ok(&'static str),
    Failed(&'a Error),
}

/// The `outcome` field's text: a word, or the error's kind as `Debug` names it.
enum Shown<'a> {
    Word(&'static str),
    Kind(&'a Error),
}

impl fmt::Display for Shown<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Word(word) => f.write_str(word),
            Self::Kind(err) => write!(f, "{:?}", err.kind()),
        }
    }
}

/// One call, as its event states it.
struct Call<'a> {
    op: Op,
    subject: Subject<'a>,
    range: Option<&'a Range<u64>>,
    bytes: Option<u64>,
    objects: Option<u64>,
    outcome: Outcome<'a>,
}

impl<'a> Call<'a> {
    fn new<T>(op: Op, subject: Subject<'a>, result: &'a Result<T>) -> Self {
        Self {
            op,
            subject,
            range: None,
            bytes: None,
            objects: None,
            outcome: match result {
                Ok(_) => Outcome::Ok("ok"),
                Err(err) => Outcome::Failed(err),
            },
        }
    }
}

/// A length as the `u64` an event records; one past `u64::MAX` (no platform has it) is left out.
fn len(n: usize) -> Option<u64> {
    u64::try_from(n).ok()
}

impl<S: Storage> Storage for TracedStorage<S> {
    fn get_range(&self, key: &Key, range: Range<u64>) -> Result<ByteSource> {
        let start = self.start();
        let result = self.inner.get_range(key, range.clone());
        let mut call = Call::new(Op::GetRange, Subject::Key(key), &result);
        call.range = Some(&range);
        call.bytes = result.as_ref().ok().and_then(|src| len(src.len()));
        self.report(start, &call);
        result
    }

    fn get(&self, key: &Key) -> Result<Bytes> {
        let start = self.start();
        let result = self.inner.get(key);
        let mut call = Call::new(Op::Get, Subject::Key(key), &result);
        call.bytes = result.as_ref().ok().and_then(|data| len(data.len()));
        self.report(start, &call);
        result
    }

    fn put(&self, key: &Key, data: Bytes) -> Result<()> {
        let size = len(data.len());
        let start = self.start();
        let result = self.inner.put(key, data);
        let mut call = Call::new(Op::Put, Subject::Key(key), &result);
        call.bytes = result.is_ok().then_some(size).flatten();
        self.report(start, &call);
        result
    }

    fn put_if_absent(&self, key: &Key, data: Bytes) -> Result<PutOutcome> {
        let size = len(data.len());
        let start = self.start();
        let result = self.inner.put_if_absent(key, data);
        let mut call = Call::new(Op::PutIfAbsent, Subject::Key(key), &result);
        match &result {
            Ok(PutOutcome::Created) => {
                call.outcome = Outcome::Ok("created");
                call.bytes = size;
            }
            // Another writer's object: nothing was written.
            Ok(PutOutcome::AlreadyExists) => call.outcome = Outcome::Ok("already_exists"),
            Err(_) => {}
        }
        self.report(start, &call);
        result
    }

    fn get_versioned(&self, key: &Key) -> Result<(Bytes, ObjectVersion)> {
        let start = self.start();
        let result = self.inner.get_versioned(key);
        let mut call = Call::new(Op::GetVersioned, Subject::Key(key), &result);
        call.bytes = result.as_ref().ok().and_then(|(data, _)| len(data.len()));
        self.report(start, &call);
        result
    }

    fn put_if_version(
        &self,
        key: &Key,
        data: Bytes,
        expected: &ObjectVersion,
    ) -> Result<ObjectVersion> {
        let size = len(data.len());
        let start = self.start();
        let result = self.inner.put_if_version(key, data, expected);
        let mut call = Call::new(Op::PutIfVersion, Subject::Key(key), &result);
        call.bytes = result.is_ok().then_some(size).flatten();
        self.report(start, &call);
        result
    }

    fn list(&self, prefix: &KeyPrefix) -> Result<Vec<ObjectMeta>> {
        let start = self.start();
        let result = self.inner.list(prefix);
        let mut call = Call::new(Op::List, Subject::Prefix(prefix), &result);
        call.objects = result.as_ref().ok().and_then(|metas| len(metas.len()));
        self.report(start, &call);
        result
    }

    fn delete(&self, key: &Key) -> Result<()> {
        let start = self.start();
        let result = self.inner.delete(key);
        let call = Call::new(Op::Delete, Subject::Key(key), &result);
        self.report(start, &call);
        result
    }

    fn capabilities(&self) -> Capabilities {
        self.inner.capabilities()
    }

    fn unsupported_reason(&self, op: Op) -> std::borrow::Cow<'static, str> {
        self.inner.unsupported_reason(op)
    }
}

// By hand: the clock is not `Debug`, and is no part of what the wrapper is.
impl<S: fmt::Debug> fmt::Debug for TracedStorage<S> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TracedStorage")
            .field("inner", &self.inner)
            .finish_non_exhaustive()
    }
}

/// A subscriber that keeps every event with all its fields, for the tests of this module and of
/// [`retry`](crate::retry). `tracing-subscriber` is not a dependency (CLAUDE.md), so it is written out here; an error
/// recorded as a `dyn Error` is kept with its whole chain of causes, as a real subscriber prints it, so a test sees a
/// cause that an event let through.
#[cfg(test)]
pub(crate) mod capture {
    use std::collections::BTreeMap;
    use std::fmt;
    use std::sync::{Arc, Mutex};

    /// One event as the subscriber saw it.
    #[derive(Debug, Clone)]
    pub(crate) struct Captured {
        pub(crate) target: String,
        pub(crate) level: tracing::Level,
        pub(crate) fields: BTreeMap<String, String>,
    }

    impl Captured {
        pub(crate) fn field(&self, name: &str) -> Option<&str> {
            self.fields.get(name).map(String::as_str)
        }

        /// Whether any field's text holds `text`.
        pub(crate) fn holds(&self, text: &str) -> bool {
            self.fields
                .iter()
                .any(|(name, value)| name.contains(text) || value.contains(text))
        }
    }

    #[derive(Default)]
    struct Recorder(Mutex<Vec<Captured>>);

    struct Fields<'a>(&'a mut BTreeMap<String, String>);

    impl tracing::field::Visit for Fields<'_> {
        fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn fmt::Debug) {
            self.0.insert(field.name().to_owned(), format!("{value:?}"));
        }
        fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
            self.0.insert(field.name().to_owned(), value.to_owned());
        }
        fn record_error(
            &mut self,
            field: &tracing::field::Field,
            value: &(dyn std::error::Error + 'static),
        ) {
            self.0.insert(
                field.name().to_owned(),
                crate::causes::Causes(value).to_string(),
            );
        }
    }

    impl tracing::Subscriber for Recorder {
        fn enabled(&self, _: &tracing::Metadata<'_>) -> bool {
            true
        }
        fn new_span(&self, _: &tracing::span::Attributes<'_>) -> tracing::span::Id {
            tracing::span::Id::from_u64(1)
        }
        fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}
        fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}
        fn event(&self, event: &tracing::Event<'_>) {
            let mut fields = BTreeMap::new();
            event.record(&mut Fields(&mut fields));
            self.0.lock().unwrap().push(Captured {
                target: event.metadata().target().to_owned(),
                level: *event.metadata().level(),
                fields,
            });
        }
        fn enter(&self, _: &tracing::span::Id) {}
        fn exit(&self, _: &tracing::span::Id) {}
    }

    /// Interested in every callsite (so it is never cached as off) and enabled for none: a thread with no subscriber
    /// of its own still records nothing, and a thread inside [`capture`] asks its recorder.
    struct Undecided;

    impl tracing::Subscriber for Undecided {
        fn register_callsite(
            &self,
            _: &'static tracing::Metadata<'static>,
        ) -> tracing::subscriber::Interest {
            tracing::subscriber::Interest::sometimes()
        }
        fn enabled(&self, _: &tracing::Metadata<'_>) -> bool {
            false
        }
        fn new_span(&self, _: &tracing::span::Attributes<'_>) -> tracing::span::Id {
            tracing::span::Id::from_u64(1)
        }
        fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}
        fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}
        fn event(&self, _: &tracing::Event<'_>) {}
        fn enter(&self, _: &tracing::span::Id) {}
        fn exit(&self, _: &tracing::span::Id) {}
    }

    /// Runs `f` with the recorder as this thread's subscriber; returns its result and every event it emitted.
    ///
    /// First installs [`Undecided`] as the test binary's global subscriber, once. tracing caches each callsite's
    /// interest when it is first hit, and while at most one subscriber is registered it asks only the default of the
    /// thread that hit it (tracing-core 0.1.36, `Dispatchers::rebuilder`): a test that runs a retry loop with no
    /// subscriber, on its own thread, would otherwise turn the callsite off for a capture on another thread
    /// (persia-cloud's `tests/capture.rs` shows the interleaving).
    pub(crate) fn capture<R>(f: impl FnOnce() -> R) -> (R, Vec<Captured>) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            tracing::subscriber::set_global_default(Undecided)
                .expect("no other global subscriber in persia-storage's unit tests");
        });
        let recorder = Arc::new(Recorder::default());
        let out = tracing::subscriber::with_default(Arc::clone(&recorder), f);
        let events = recorder.0.lock().unwrap().clone();
        (out, events)
    }

    // The leak tests below are only as good as this: an error recorded as a `dyn Error` shows its causes.
    #[test]
    fn an_error_recorded_as_an_error_shows_its_causes() {
        let err = crate::Error::Transient {
            op: crate::Op::Get,
            target: "k".into(),
            source: "FAKE-SECRET-123".into(),
        };
        let ((), events) = capture(|| {
            tracing::debug!(
                error = &err as &(dyn std::error::Error + 'static),
                n = 3u64,
                "m"
            );
        });
        assert_eq!(events.len(), 1);
        assert!(events[0].holds("FAKE-SECRET-123"), "{events:?}");
        assert_eq!(events[0].field("n"), Some("3"));
        assert_eq!(events[0].field("message"), Some("m"));
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{Duration, SystemTime};

    use bytes::Bytes;

    use super::TracedStorage;
    use super::capture::{Captured, capture};
    use crate::faulty::{Fault, FaultyStorage, Trigger};
    use crate::retry::{Clock, ManualClock};
    use crate::{
        ByteSource, Capabilities, Error, Key, KeyPrefix, MemoryStorage, ObjectMeta, ObjectVersion,
        Op, PutOutcome, Result, Storage,
    };

    fn key(s: &str) -> Key {
        Key::new(s).unwrap()
    }

    /// The one event a call emitted, checked for what every call event shares; `names` are its fields besides
    /// `message`, `op`, `outcome` and `elapsed_ms`.
    fn one(events: Vec<Captured>, op: &str, outcome: &str, names: &[&str]) -> Captured {
        assert_eq!(events.len(), 1, "{events:?}");
        let event = events.into_iter().next().unwrap();
        assert_eq!(event.target, "persia_storage::traced");
        assert_eq!(event.level, tracing::Level::DEBUG);
        assert_eq!(event.field("message"), Some("storage request"));
        assert_eq!(event.field("op"), Some(op));
        assert_eq!(event.field("outcome"), Some(outcome), "{event:?}");
        let mut expected: BTreeSet<&str> = ["message", "op", "outcome", "elapsed_ms"].into();
        expected.extend(names);
        let found: BTreeSet<&str> = event.fields.keys().map(String::as_str).collect();
        assert_eq!(found, expected, "{event:?}");
        event
    }

    #[test]
    fn every_call_is_forwarded_and_stated_as_one_event() {
        let traced = TracedStorage::new(MemoryStorage::new());
        let k = key("segments/c/1.seg");
        let data = Bytes::from_static(b"hello world");

        let (out, events) = capture(|| traced.put(&k, data.clone()));
        out.unwrap();
        let e = one(events, "put", "ok", &["key", "bytes"]);
        assert_eq!(
            (e.field("key"), e.field("bytes")),
            (Some("segments/c/1.seg"), Some("11"))
        );

        let other = key("segments/c/2.seg");
        let (out, events) = capture(|| traced.put_if_absent(&other, Bytes::from_static(b"abc")));
        assert_eq!(out.unwrap(), PutOutcome::Created);
        let e = one(events, "put_if_absent", "created", &["key", "bytes"]);
        assert_eq!(
            (e.field("key"), e.field("bytes")),
            (Some("segments/c/2.seg"), Some("3"))
        );
        let (out, events) = capture(|| traced.put_if_absent(&other, Bytes::from_static(b"xyz")));
        assert_eq!(out.unwrap(), PutOutcome::AlreadyExists);
        one(events, "put_if_absent", "already_exists", &["key"]);

        let lease = key("LEASE");
        traced.put(&lease, "abc".into()).unwrap();
        let (out, events) = capture(|| traced.get_versioned(&lease));
        let (found, version) = out.unwrap();
        assert_eq!(found, "abc");
        let e = one(events, "get_versioned", "ok", &["key", "bytes"]);
        assert_eq!(e.field("bytes"), Some("3"));
        let (out, events) = capture(|| traced.put_if_version(&lease, "abcd".into(), &version));
        out.unwrap();
        let e = one(events, "put_if_version", "ok", &["key", "bytes"]);
        assert_eq!(e.field("bytes"), Some("4"));
        let (out, events) = capture(|| traced.put_if_version(&lease, "late".into(), &version));
        out.unwrap_err();
        one(events, "put_if_version", "Conflict", &["key", "error"]);

        let (out, events) = capture(|| traced.get(&k));
        assert_eq!(out.unwrap(), data);
        let e = one(events, "get", "ok", &["key", "bytes"]);
        assert_eq!(e.field("bytes"), Some("11"));

        let (out, events) = capture(|| traced.get_range(&k, 2..7));
        let src = out.unwrap();
        assert_eq!((src.base_offset(), &*src), (2, &b"llo w"[..]));
        let e = one(
            events,
            "get_range",
            "ok",
            &["key", "range_start", "range_end", "bytes"],
        );
        assert_eq!(
            (
                e.field("range_start"),
                e.field("range_end"),
                e.field("bytes")
            ),
            (Some("2"), Some("7"), Some("5"))
        );

        let prefix = KeyPrefix::new("segments/").unwrap();
        let (out, events) = capture(|| traced.list(&prefix));
        let listed: Vec<Key> = out.unwrap().into_iter().map(|m| m.key).collect();
        assert_eq!(listed, [k.clone(), other.clone()]);
        let e = one(events, "list", "ok", &["prefix", "objects"]);
        assert_eq!(
            (e.field("prefix"), e.field("objects")),
            (Some("segments/"), Some("2"))
        );

        let (out, events) = capture(|| traced.delete(&k));
        out.unwrap();
        one(events, "delete", "ok", &["key"]);
        assert!(
            traced.inner().get(&k).is_err(),
            "the delete reached the store"
        );

        let (caps, events) = capture(|| traced.capabilities());
        assert_eq!(caps, MemoryStorage::new().capabilities());
        assert!(events.is_empty(), "{events:?}");
        assert_eq!(traced.into_inner().get(&other).unwrap(), &b"abc"[..]);
    }

    /// A clock shared by the faulty store, whose latency moves it, and the wrapper, which reads it.
    struct Shared(Arc<ManualClock>);

    impl Clock for Shared {
        fn sleep(&self, duration: Duration) {
            self.0.sleep(duration);
        }
        fn now(&self) -> SystemTime {
            self.0.now()
        }
        fn monotonic(&self) -> Duration {
            self.0.monotonic()
        }
    }

    #[test]
    fn the_time_a_call_took_is_measured_on_the_wrappers_clock() {
        let clock = Arc::new(ManualClock::new(SystemTime::UNIX_EPOCH));
        let faulty =
            FaultyStorage::new(MemoryStorage::new(), 1).with_clock(Shared(Arc::clone(&clock)));
        faulty.inject(
            Trigger::Nth(Op::Put, 1),
            Fault::Latency(Duration::from_millis(1500)),
        );
        let traced = TracedStorage::with_clock(faulty, Arc::clone(&clock) as Arc<dyn Clock>);
        let (out, events) = capture(|| traced.put(&key("k"), Bytes::from_static(b"v")));
        out.unwrap();
        let e = one(events, "put", "ok", &["key", "bytes"]);
        assert_eq!(e.field("elapsed_ms"), Some("1500"));
        let (_, events) = capture(|| traced.get(&key("k")));
        assert_eq!(
            one(events, "get", "ok", &["key", "bytes"]).field("elapsed_ms"),
            Some("0")
        );
    }

    #[test]
    fn a_failed_call_is_its_kind_and_top_level_message() {
        let faulty = FaultyStorage::new(MemoryStorage::new(), 1);
        faulty.inject(Trigger::Nth(Op::Put, 1), Fault::Io);
        faulty.inject(Trigger::Nth(Op::List, 1), Fault::Transient);
        let traced = TracedStorage::new(faulty);

        let (out, events) = capture(|| traced.put(&key("k"), Bytes::from_static(b"v")));
        let err = out.unwrap_err();
        let e = one(events, "put", "Io", &["key", "error"]);
        assert_eq!(e.field("error"), Some(err.to_string().as_str()));
        assert_eq!(e.field("error"), Some(r#"I/O error in put of "k""#));
        assert!(!e.holds("injected"), "a cause stays out: {e:?}");

        let prefix = KeyPrefix::new("p/").unwrap();
        let (out, events) = capture(|| traced.list(&prefix));
        assert!(out.unwrap_err().is_retryable());
        let e = one(events, "list", "Transient", &["prefix", "error"]);
        assert_eq!(
            e.field("error"),
            Some(r#"transient failure in list of "p/""#)
        );
        assert!(!e.holds("injected"), "a cause stays out: {e:?}");

        let (out, events) = capture(|| traced.get(&key("missing")));
        assert!(matches!(out, Err(Error::NotFound { .. })));
        let e = one(events, "get", "NotFound", &["key", "error"]);
        assert_eq!(e.field("error"), Some("object missing not found"));

        #[allow(clippy::reversed_empty_ranges)] // an inverted range is the error
        let (out, events) = capture(|| traced.get_range(&key("missing"), 5..4));
        assert!(out.is_err());
        one(
            events,
            "get_range",
            "InvalidInput",
            &["key", "range_start", "range_end", "error"],
        );
        assert_eq!(traced.inner().pending(), []);
    }

    /// Fails every call with an error whose cause holds a secret, as a library's error can hold a request's URL.
    #[derive(Debug)]
    struct Leaky;

    fn leak(op: Op) -> Error {
        Error::Transient {
            op,
            target: "k".into(),
            source: "https://bucket.example/k?X-Amz-Signature=FAKE-SECRET-123".into(),
        }
    }

    impl Storage for Leaky {
        fn get_range(&self, _: &Key, _: core::ops::Range<u64>) -> Result<ByteSource> {
            Err(leak(Op::GetRange))
        }
        fn get(&self, _: &Key) -> Result<Bytes> {
            Err(leak(Op::Get))
        }
        fn put(&self, _: &Key, _: Bytes) -> Result<()> {
            Err(leak(Op::Put))
        }
        fn put_if_absent(&self, _: &Key, _: Bytes) -> Result<PutOutcome> {
            Err(leak(Op::PutIfAbsent))
        }
        fn get_versioned(&self, _: &Key) -> Result<(Bytes, ObjectVersion)> {
            Err(leak(Op::GetVersioned))
        }
        fn put_if_version(&self, _: &Key, _: Bytes, _: &ObjectVersion) -> Result<ObjectVersion> {
            Err(leak(Op::PutIfVersion))
        }
        fn list(&self, _: &KeyPrefix) -> Result<Vec<ObjectMeta>> {
            Err(leak(Op::List))
        }
        fn delete(&self, _: &Key) -> Result<()> {
            Err(leak(Op::Delete))
        }
        fn capabilities(&self) -> Capabilities {
            Capabilities {
                conditional_put: true,
                compare_and_swap: false,
                strong_list: false,
                append: true,
            }
        }
    }

    #[test]
    fn no_event_holds_an_errors_causes() {
        let traced = TracedStorage::new(Leaky);
        let k = key("k");
        let prefix = KeyPrefix::new("k").unwrap();
        let (errors, events) = capture(|| {
            vec![
                traced.get_range(&k, 0..1).unwrap_err(),
                traced.get(&k).unwrap_err(),
                traced.put(&k, Bytes::new()).unwrap_err(),
                traced.put_if_absent(&k, Bytes::new()).unwrap_err(),
                traced.get_versioned(&k).unwrap_err(),
                traced
                    .put_if_version(&k, Bytes::new(), &ObjectVersion::new("1"))
                    .unwrap_err(),
                traced.list(&prefix).unwrap_err(),
                traced.delete(&k).unwrap_err(),
            ]
        });
        assert_eq!(events.len(), 8, "{events:?}");
        for (event, err) in events.iter().zip(&errors) {
            assert_eq!(event.field("outcome"), Some("Transient"));
            assert_eq!(event.field("error"), Some(err.to_string().as_str()));
            assert!(!event.holds("FAKE-SECRET-123"), "{event:?}");
            assert!(!event.holds("bucket.example"), "{event:?}");
        }
        assert_eq!(traced.capabilities(), Leaky.capabilities());
    }

    /// Counts how often the wrapper reads the time.
    #[derive(Default)]
    struct Counting(AtomicU64);

    impl Clock for Counting {
        fn sleep(&self, _: Duration) {}
        fn monotonic(&self) -> Duration {
            Duration::from_millis(self.0.fetch_add(1, Ordering::Relaxed))
        }
    }

    #[test]
    fn the_clock_is_read_only_while_debug_events_are_listened_to() {
        let clock = Arc::new(Counting::default());
        let traced =
            TracedStorage::with_clock(MemoryStorage::new(), Arc::clone(&clock) as Arc<dyn Clock>);
        traced.put(&key("k"), Bytes::from_static(b"v")).unwrap();
        traced.get(&key("k")).unwrap();
        assert_eq!(clock.0.load(Ordering::Relaxed), 0, "nobody listens");
        let (out, _) = capture(|| traced.get(&key("k")));
        out.unwrap();
        assert_eq!(clock.0.load(Ordering::Relaxed), 2, "the start and the end");
    }

    #[test]
    fn debug_shows_the_inner_store() {
        let text = format!("{:?}", TracedStorage::new(MemoryStorage::new()));
        assert!(text.starts_with("TracedStorage"), "{text}");
        assert!(text.contains("MemoryStorage"), "{text}");
    }
}
