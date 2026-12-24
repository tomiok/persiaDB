//! A hand-written `tracing` subscriber that keeps every event as one line of text (tracing-subscriber is for the
//! binaries only): its level, its target and each field as `name=value`. Install it with [`Capture::during`] for
//! events on the calling thread (never with a bare `with_default`: see `keep_callsites_on`), or `set_global_default`
//! in a test binary of its own to also see the I/O thread's.

use std::fmt::Write as _;
use std::sync::{Arc, Mutex};

/// One event, as text.
#[derive(Debug, Clone)]
pub struct Line {
    pub level: tracing::Level,
    pub target: String,
    /// `name=value` for each field, `message` included, space-separated.
    pub fields: String,
}

impl Line {
    /// The whole event as one string, for searching.
    pub fn text(&self) -> String {
        format!("{} {} {}", self.level, self.target, self.fields)
    }
}

/// Keeps every event it is given.
#[derive(Debug, Default, Clone)]
pub struct Capture(Arc<Mutex<Vec<Line>>>);

impl Capture {
    pub fn lines(&self) -> Vec<Line> {
        self.0.lock().unwrap().clone()
    }

    /// Every event, one string each.
    pub fn texts(&self) -> Vec<String> {
        self.lines().iter().map(Line::text).collect()
    }

    /// Runs `f` with this capture as the thread's subscriber.
    pub fn during<T>(&self, f: impl FnOnce() -> T) -> T {
        keep_callsites_on();
        tracing::subscriber::with_default(self.clone(), f)
    }
}

/// Installs [`Undecided`] as the binary's global subscriber, once. tracing caches each callsite's interest when it is
/// first hit, and while at most one subscriber is registered it asks only the default of the thread that hit it
/// (tracing-core 0.1.36, `Dispatchers::rebuilder`): a test with no subscriber that hits a callsite first, on its own
/// thread, would turn the callsite off for a capture on another thread, and the capture would miss its events (a
/// "budget spent" event, missed once in 14 loaded runs of `timeouts`). With `Undecided` registered for good, no
/// callsite is ever cached as off. A binary that sets a global subscriber of its own (`secrets.rs`, a `Capture`, which
/// is interested in every callsite too) does not use [`Capture::during`].
fn keep_callsites_on() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        tracing::subscriber::set_global_default(Undecided)
            .expect("no other global subscriber in a binary that uses `Capture::during`");
    });
}

/// Interested in every callsite (so it is never cached as off) and enabled for none: a thread with no subscriber of
/// its own still records nothing, and a thread inside [`Capture::during`] asks its capture.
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

struct Fields<'a>(&'a mut String);

impl tracing::field::Visit for Fields<'_> {
    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        if !self.0.is_empty() {
            self.0.push(' ');
        }
        write!(self.0, "{}={value:?}", field.name()).unwrap();
    }

    fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
        if !self.0.is_empty() {
            self.0.push(' ');
        }
        write!(self.0, "{}={value}", field.name()).unwrap();
    }

    fn record_error(
        &mut self,
        field: &tracing::field::Field,
        value: &(dyn std::error::Error + 'static),
    ) {
        // As a subscriber would print it: the whole chain, so a test sees whatever a cause would leak.
        let mut text = value.to_string();
        let mut next = value.source();
        while let Some(cause) = next {
            write!(text, ": {cause}").unwrap();
            next = cause.source();
        }
        self.record_str(field, &text);
    }
}

impl tracing::Subscriber for Capture {
    fn enabled(&self, _: &tracing::Metadata<'_>) -> bool {
        true
    }

    fn new_span(&self, span: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        // A span's fields are kept as an event of their own, so nothing a span records escapes the search.
        let mut fields = String::new();
        span.record(&mut Fields(&mut fields));
        self.0.lock().unwrap().push(Line {
            level: *span.metadata().level(),
            target: format!("span {}", span.metadata().target()),
            fields,
        });
        tracing::span::Id::from_u64(1)
    }

    fn record(&self, _: &tracing::span::Id, values: &tracing::span::Record<'_>) {
        let mut fields = String::new();
        values.record(&mut Fields(&mut fields));
        self.0.lock().unwrap().push(Line {
            level: tracing::Level::TRACE,
            target: "span record".to_owned(),
            fields,
        });
    }

    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}

    fn event(&self, event: &tracing::Event<'_>) {
        let mut fields = String::new();
        event.record(&mut Fields(&mut fields));
        self.0.lock().unwrap().push(Line {
            level: *event.metadata().level(),
            target: event.metadata().target().to_owned(),
            fields,
        });
    }

    fn enter(&self, _: &tracing::span::Id) {}

    fn exit(&self, _: &tracing::span::Id) {}
}
