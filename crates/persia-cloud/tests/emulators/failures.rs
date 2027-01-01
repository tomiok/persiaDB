//! Calls cut off between the store and a real server, and refusals only a real server's timing shows (SPEC §10.1,
//! §10.1.2). The cuts are `relay`'s: the server applied what it was sent, and the store never learnt it.

// Helpers of these tests fail them by panicking.
#![allow(clippy::panic)]

use std::sync::Barrier;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::Duration;

use bytes::Bytes;
use persia_cloud::{CloudOptions, CloudStorage, Credentials};
use persia_storage::retry::RetryPolicy;
use persia_storage::{Error, ErrorKind, PutOutcome, Storage};

use super::common::{Rng, bounded, seed};
use super::relay::{Break, Relay};
use super::{AZURITE_KEY, fresh, gcs_shim_endpoint, key, listed, open, place};

const SERVERS: [&str; 3] = ["MinIO", "Azurite", "fake-gcs-server"];
/// A hang detector for all of a test's cases on one server, never pacing: they take seconds, and longer on emulators
/// that hold earlier runs' objects.
const LIMIT: Duration = Duration::from_secs(300);
/// More attempts than any test's cuts can use up.
const PATIENT: RetryPolicy = RetryPolicy {
    max_attempts: 40,
    base_delay: Duration::from_millis(2),
    max_delay: Duration::from_millis(50),
};

/// `host:port` of the server `name` (fake-gcs-server's is `gcs_shim`'s).
pub(super) fn address(name: &str) -> String {
    match name {
        "MinIO" => "127.0.0.1:9000".to_owned(),
        "Azurite" => "127.0.0.1:10000".to_owned(),
        _ => gcs_shim_endpoint().trim_start_matches("http://").to_owned(),
    }
}

/// A store at `place` of the server `name`, reached through `endpoint`.
pub(super) fn store(
    name: &str,
    endpoint: &str,
    place: &str,
    options: CloudOptions,
) -> CloudStorage {
    match name {
        "MinIO" => open(
            &format!("s3://{place}"),
            options
                .endpoint(endpoint)
                .credentials(Credentials::aws_keys("persia", "persia-dev-password")),
        ),
        "Azurite" => open(
            &format!("az://devstoreaccount1/{place}"),
            options
                .endpoint(format!("{endpoint}/devstoreaccount1"))
                .credentials(Credentials::azure_access_key(AZURITE_KEY)),
        ),
        _ => open(
            &format!("gs://{place}"),
            options.endpoint(endpoint).skip_signature(true),
        ),
    }
}

pub(super) fn direct(name: &str, place: &str) -> CloudStorage {
    let endpoint = format!("http://{}", address(name));
    store(name, &endpoint, place, CloudOptions::new())
}

fn relay(name: &str, plan: impl Fn(usize) -> Break + Send + Sync + 'static) -> Relay {
    Relay::start(address(name).parse().unwrap(), plan)
}

/// Runs `test` for each server at once.
pub(super) fn on_each_server(test: impl Fn(&'static str) + Copy + Send + 'static) {
    let threads =
        SERVERS.map(|name| thread::spawn(move || bounded(name, LIMIT, move || test(name))));
    for thread in threads {
        if let Err(panic) = thread.join() {
            std::panic::resume_unwind(panic);
        }
    }
}

/// What the calls of `a_call_cut_off_is_transient_and_a_retry_resolves_it` write, and what is there before.
const NEW: u8 = b'n';
const OLD: u8 = b'o';
const LEN: usize = 300_000;

fn object(byte: u8) -> Bytes {
    vec![byte; LEN].into()
}

/// The first byte of the whole object, or `None` for a missing one: any other object is torn.
fn state(store: &CloudStorage, context: &str) -> Option<u8> {
    match store.get(&key("k")) {
        Ok(found) if found == object(NEW) => Some(NEW),
        Ok(found) if found == object(OLD) => Some(OLD),
        Ok(found) => panic!("{context}: a torn object of {} bytes", found.len()),
        Err(Error::NotFound { .. }) => None,
        Err(err) => panic!("{context}: {err:?}"),
    }
}

/// A call as the table below makes it: its name, the object before it, the call and its answer as text, the answer once
/// it is resolved, and the object after it.
type Call = (
    &'static str,
    Option<u8>,
    fn(&CloudStorage) -> Result<String, Error>,
    &'static str,
    Option<u8>,
);

fn calls() -> [Call; 7] {
    let create = |store: &CloudStorage| {
        let outcome = store.put_if_absent(&key("k"), object(NEW));
        outcome.map(|outcome| format!("{outcome:?}"))
    };
    [
        ("create", None, create, "Created", Some(NEW)),
        (
            "create, taken",
            Some(OLD),
            create,
            "AlreadyExists",
            Some(OLD),
        ),
        (
            "put",
            Some(OLD),
            |store| store.put(&key("k"), object(NEW)).map(|()| String::new()),
            "",
            Some(NEW),
        ),
        (
            "get",
            Some(OLD),
            |store| {
                store
                    .get(&key("k"))
                    .map(|found| (found == object(OLD)).to_string())
            },
            "true",
            Some(OLD),
        ),
        (
            "get_range",
            Some(OLD),
            |store| {
                let end = u64::try_from(LEN).unwrap() - 1;
                let found = store.get_range(&key("k"), 1..end);
                found.map(|found| (*found == object(OLD)[1..LEN - 1]).to_string())
            },
            "true",
            Some(OLD),
        ),
        (
            "list",
            Some(OLD),
            |store| {
                let found = store.list(&persia_storage::KeyPrefix::new("").unwrap());
                found.map(|found| format!("{} of {}", found.len(), found[0].size))
            },
            "1 of 300000",
            Some(OLD),
        ),
        (
            "delete",
            Some(OLD),
            |store| store.delete(&key("k")).map(|()| String::new()),
            "",
            None,
        ),
    ]
}

#[test]
fn a_call_cut_off_is_transient_and_a_retry_resolves_it() {
    // SPEC §10.1: an error leaves the outcome of a write unknown, and a retry finds it out. The answer is lost with the
    // write applied (so a create finds its own bytes), or never comes, or an upload stops half way (nothing is there).
    on_each_server(|name| {
        for (cut, break_) in [
            ("the answer lost", Break::Answer(0)),
            ("no answer", Break::Stall(0)),
            ("half an upload", Break::Request(LEN / 2)),
        ] {
            for (call, before, run, resolved, after) in calls() {
                let half = matches!(break_, Break::Request(_));
                if half && !["create", "create, taken", "put"].contains(&call) {
                    continue; // Its request is shorter than the cut.
                }
                for policy in [RetryPolicy::NONE, PATIENT] {
                    let retries = policy.max_attempts > 1;
                    let context = format!("{name}, {call}, {cut}, retries: {retries}");
                    let place = place();
                    let server = direct(name, &place);
                    if let Some(byte) = before {
                        server.put(&key("k"), object(byte)).unwrap();
                    }
                    let relay = relay(name, move |n| if n == 0 { break_ } else { Break::None });
                    // Short only where nothing else ends the call: on a slow machine it could end one before its cut.
                    let stalled = matches!(break_, Break::Stall(_));
                    let idle = Duration::from_millis(if stalled { 400 } else { 30_000 });
                    let options = CloudOptions::new().retry(policy).idle_timeout(idle);
                    let through = store(name, &relay.endpoint, &place, options);
                    let answer = run(&through);
                    if retries {
                        assert_eq!(answer.unwrap(), resolved, "{context}");
                        assert_eq!(state(&server, &context), after, "{context}");
                        assert!(relay.connections() > 1, "{context}: nothing was cut");
                    } else if half && matches!(answer.as_deref(), Ok("AlreadyExists")) {
                        // A server may refuse a taken key from the head alone, before the cut.
                        assert_eq!(state(&server, &context), before, "{context}");
                    } else {
                        assert_eq!(
                            answer.unwrap_err().kind(),
                            ErrorKind::Transient,
                            "{context}"
                        );
                        let found = state(&server, &context);
                        if stalled {
                            // The store may give up before the server applies the call: either is right.
                            assert!(found == before || found == after, "{context}: {found:?}");
                        } else {
                            assert_eq!(found, if half { before } else { after }, "{context}");
                        }
                    }
                }
            }
        }
    });
}

#[test]
fn a_chain_of_creates_over_cut_connections_has_one_winner_a_key() {
    // SPEC §10.4's manifests: writers with a store each race for every key of a chain, while every connection breaks
    // sooner or later. Nobody's win is lost (a lost answer resolved as another's) or given twice.
    const WRITERS: usize = 5;
    const KEYS: usize = 40;
    let seed = seed(
        "a_chain_of_creates_over_cut_connections_has_one_winner_a_key",
        0x5EED_0401,
    );
    on_each_server(move |name| {
        let place = place();
        let relay = relay(name, move |n| {
            let mut rng = Rng::new(seed ^ u64::try_from(n).unwrap().wrapping_mul(0x9E37_79B9));
            if rng.chance(70) {
                Break::Answer(300 * rng.index(12))
            } else {
                Break::Request(900 * rng.index(12))
            }
        });
        let barrier = Barrier::new(WRITERS);
        let winners: Vec<AtomicUsize> = (0..KEYS).map(|_| AtomicUsize::new(WRITERS)).collect();
        let manifest = |n: usize| key(&format!("manifests/{n:020}.mf"));
        let body = |n: usize, writer: usize| {
            Bytes::from(format!("{n} by {writer} {}", "x".repeat(n * 131 % 900)))
        };
        thread::scope(|scope| {
            for writer in 0..WRITERS {
                let (relay, place, barrier, winners) = (&relay, &place, &barrier, &winners);
                scope.spawn(move || {
                    let options = CloudOptions::new()
                        .retry(PATIENT)
                        .jitter_seed(seed ^ u64::try_from(writer).unwrap());
                    let store = store(name, &relay.endpoint, place, options);
                    let mut answers = Vec::new();
                    for n in 0..KEYS {
                        barrier.wait();
                        // Kept, not unwrapped: a panic here would leave the others at the barrier.
                        answers.push(store.put_if_absent(&manifest(n), body(n, writer)));
                    }
                    for (n, answer) in answers.into_iter().enumerate() {
                        if answer.unwrap() == PutOutcome::Created {
                            let before = winners[n].swap(writer, Ordering::SeqCst);
                            assert_eq!(before, WRITERS, "{name}, seed {seed}: two winners of {n}");
                        }
                    }
                });
            }
        });
        let server = direct(name, &place);
        for (n, winner) in winners.iter().enumerate() {
            let winner = winner.load(Ordering::SeqCst);
            assert_ne!(winner, WRITERS, "{name}, seed {seed}: no winner of {n}");
            let found = server.get(&manifest(n)).unwrap();
            assert_eq!(found, body(n, winner), "{name}, seed {seed}: key {n}");
        }
        assert_eq!(listed(&server, "").len(), KEYS, "{name}");
        assert!(relay.connections() > WRITERS * 2, "{name}: nothing was cut");
    });
}

/// The first answer of `call` that is not `Transient`, of five.
fn answered<T>(call: impl Fn() -> Result<T, Error>) -> Result<T, Error> {
    let mut last = call();
    for _ in 1..5 {
        match &last {
            Err(err) if err.kind() == ErrorKind::Transient => last = call(),
            _ => break,
        }
    }
    last
}

#[test]
fn a_large_upload_refused_before_it_is_read_keeps_the_refusal() {
    // These servers answer from the head of the request, with most of the body unsent, and may close the connection:
    // the answer must not become the failed upload's `Transient`. One attempt a call, so no retry of the store hides it.
    // A server's close can still discard an answer on its way (TCP's reset), so one of a few calls has to get it.
    let body = Bytes::from(vec![NEW; 16 << 20]);
    for name in ["MinIO", "Azurite"] {
        let endpoint = format!("http://{}", address(name));
        let once = |place: &str| {
            let options = CloudOptions::new().retry(RetryPolicy::NONE);
            store(name, &endpoint, place, options)
        };
        let taken = once(&place());
        taken.put(&key("k"), "old".into()).unwrap();
        let outcome = answered(|| taken.put_if_absent(&key("k"), body.clone()));
        assert_eq!(outcome.unwrap(), PutOutcome::AlreadyExists, "{name}");
        assert_eq!(taken.get(&key("k")).unwrap(), "old", "{name}");

        let nowhere = once(&format!("{}/{}", super::NO_BUCKET, fresh()));
        let err = answered(|| nowhere.put(&key("k"), body.clone())).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::Io, "{name}: {err:?}");
    }
}

#[test]
fn a_range_past_what_a_server_can_count_is_a_short_read() {
    // An offset from damaged metadata: past 2^53 (Azurite's numbers) and 2^63 (Go's), where a server may ignore the
    // header and send the whole object. It is corruption (SPEC §10.1), whatever the server answers.
    on_each_server(|name| {
        let server = direct(name, &place());
        for (object, size) in [("empty", 0u64), ("small", 10)] {
            let body = vec![NEW; usize::try_from(size).unwrap()];
            server.put(&key(object), body.into()).unwrap();
            for range in [
                0..(1 << 53) + 1,
                0..1 << 63,
                0..u64::MAX,
                (1 << 63)..(1 << 63) + 1,
                u64::MAX - 1..u64::MAX,
                u64::MAX..u64::MAX,
            ] {
                match server.get_range(&key(object), range.clone()) {
                    Err(Error::ShortRead { returned, .. }) => {
                        assert_eq!(
                            returned,
                            size.saturating_sub(range.start),
                            "{name} {range:?}"
                        );
                    }
                    other => panic!("{name}, {object}, {range:?}: {other:?}"),
                }
            }
        }
    });
}
