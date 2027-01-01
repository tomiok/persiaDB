//! Requests a client gave up on that reach the server later (ADR-0081; ROADMAP 12.1.39; SPEC §10.1.2, "A request given
//! up on"). The first four tests show what each server does with one, and so why the remote protocol may not rely on a
//! call's answer alone: they pin the hazard, not a behaviour Persia wants. The last two show what stops it.

use std::time::Duration;

use persia_cloud::{CloudOptions, CloudStorage};
use persia_storage::retry::RetryPolicy;
use persia_storage::{Error, ErrorKind, PutOutcome, Storage};

use super::failures::{address, direct, on_each_server, store};
use super::relay::Held;
use super::{key, place};

/// A server, a store that reaches it at once, and one whose first request is held.
struct Late {
    held: Held,
    through: CloudStorage,
    server: CloudStorage,
}

fn late(name: &str, policy: RetryPolicy) -> Late {
    let place = place();
    let held = Held::start(address(name).parse().unwrap());
    let options = CloudOptions::new()
        .retry(policy)
        .idle_timeout(Duration::from_secs(2));
    Late {
        through: store(name, &held.endpoint, &place, options),
        server: direct(name, &place),
        held,
    }
}

/// The retries of a call whose first request is held: the next one is answered.
fn retried() -> RetryPolicy {
    RetryPolicy {
        base_delay: Duration::from_millis(2),
        ..RetryPolicy::default()
    }
}

fn is_missing(store: &CloudStorage) -> bool {
    matches!(store.get(&key("k")), Err(Error::NotFound { .. }))
}

#[test]
fn a_late_put_undoes_a_newer_one() {
    on_each_server(|name| {
        let late = late(name, retried());
        late.through.put(&key("k"), "one".into()).unwrap();
        late.through.put(&key("k"), "two".into()).unwrap();
        assert_eq!(late.server.get(&key("k")).unwrap(), "two", "{name}");
        let status = late.held.deliver(name);
        assert!((200..300).contains(&status), "{name}: {status}");
        assert_eq!(late.server.get(&key("k")).unwrap(), "one", "{name}");
    });
}

#[test]
fn a_late_create_lands_after_its_writer_read_nothing() {
    on_each_server(|name| {
        let late = late(name, RetryPolicy::NONE);
        let err = late
            .through
            .put_if_absent(&key("k"), "mine".into())
            .unwrap_err();
        assert_eq!(err.kind(), ErrorKind::Transient, "{name}: {err:?}");
        assert!(is_missing(&late.server), "{name}");
        let status = late.held.deliver(name);
        assert!((200..300).contains(&status), "{name}: {status}");
        assert_eq!(late.server.get(&key("k")).unwrap(), "mine", "{name}");
    });
}

#[test]
fn a_late_create_brings_back_a_deleted_object() {
    on_each_server(|name| {
        let late = late(name, retried());
        let outcome = late.through.put_if_absent(&key("k"), "gone".into());
        assert_eq!(outcome.unwrap(), PutOutcome::Created, "{name}");
        late.through.delete(&key("k")).unwrap();
        assert!(is_missing(&late.server), "{name}");
        let status = late.held.deliver(name);
        assert!((200..300).contains(&status), "{name}: {status}");
        assert_eq!(late.server.get(&key("k")).unwrap(), "gone", "{name}");
    });
}

#[test]
fn a_late_delete_removes_an_object_created_again() {
    // A blob's manifest: its key is the content's hash, so the same bytes stored again have it again.
    on_each_server(|name| {
        let late = late(name, retried());
        late.server.put(&key("k"), "blob".into()).unwrap();
        late.through.delete(&key("k")).unwrap();
        let outcome = late.through.put_if_absent(&key("k"), "blob".into());
        assert_eq!(outcome.unwrap(), PutOutcome::Created, "{name}");
        let status = late.held.deliver(name);
        assert!((200..300).contains(&status), "{name}: {status}");
        assert!(is_missing(&late.server), "{name}");
    });
}

#[test]
fn a_late_create_is_refused_once_its_key_is_taken() {
    // ADR-0081, rules 2 and 3: by the writer's own repeat, or by another writer.
    on_each_server(|name| {
        let own = late(name, retried());
        let outcome = own.through.put_if_absent(&key("k"), "mine".into());
        assert_eq!(outcome.unwrap(), PutOutcome::Created, "{name}");
        let other = late(name, RetryPolicy::NONE);
        let err = other.through.put_if_absent(&key("k"), "mine".into());
        assert_eq!(err.unwrap_err().kind(), ErrorKind::Transient, "{name}");
        let outcome = other.server.put_if_absent(&key("k"), "theirs".into());
        assert_eq!(outcome.unwrap(), PutOutcome::Created, "{name}");
        for (late, kept) in [(own, "mine"), (other, "theirs")] {
            let status = late.held.deliver(name);
            assert!([409, 412].contains(&status), "{name}: {status}");
            assert_eq!(late.server.get(&key("k")).unwrap(), kept, "{name}");
        }
    });
}

#[test]
fn a_late_swap_is_refused() {
    // ADR-0081, rule 1: why the lease changes only by a compare-and-swap. A plain put would undo the newer one (the
    // first test).
    on_each_server(|name| {
        let late = late(name, RetryPolicy::NONE);
        late.server.put(&key("LEASE"), "one".into()).unwrap();
        let (_, first) = late.server.get_versioned(&key("LEASE")).unwrap();
        let mine = late
            .through
            .put_if_version(&key("LEASE"), "two".into(), &first);
        assert_eq!(mine.unwrap_err().kind(), ErrorKind::Transient, "{name}");
        late.server
            .put_if_version(&key("LEASE"), "theirs".into(), &first)
            .unwrap();
        assert_eq!(late.held.deliver(name), 412, "{name}");
        assert_eq!(late.server.get(&key("LEASE")).unwrap(), "theirs", "{name}");
    });
}
