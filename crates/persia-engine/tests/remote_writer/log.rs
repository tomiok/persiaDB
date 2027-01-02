//! The log of a database in an object store (SPEC §10.4 "The log", ADR-0082; ROADMAP 12.3.4).

use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use bytes::Bytes;
use persia_engine::db::{DatabaseError, DatabaseOptions, MergeOutcome, RemoteWriter};
use persia_engine::lease::LeaseError;
use persia_engine::wal::{Durability, LogHeader, LogKind, LogObject};
use persia_storage::retry::{Clock, ManualClock};
use persia_storage::{Key, Op, PutOutcome, Storage};

use super::net::{Fate, Net};
use super::{
    LEASE, create, doc, hits, open, open_by, options, put, reader, remote, schema, shown,
    stopwatch, with_collection,
};

pub fn key(n: u64) -> String {
    format!("wal/{n:020}.wal")
}

fn store_key(n: u64) -> Key {
    Key::new(key(n)).unwrap()
}

fn log(db: &mut RemoteWriter, id: &str, text: &str, durability: Durability) {
    db.put("c", &doc(id, text), durability).unwrap();
}

/// The clock of a writer for which the other one's lease has ended, while it has not for that one.
fn ahead(net: &Net) -> Arc<ManualClock> {
    Arc::new(ManualClock::new(net.clock.now() + LEASE))
}

/// Each object of the log: its writer's token and its kind.
fn owners(net: &Net) -> Vec<(u64, LogKind)> {
    net.keys("wal/")
        .iter()
        .enumerate()
        .map(|(n, k)| {
            let bytes = net.store.get(&Key::new(k.clone()).unwrap()).unwrap();
            let header = LogHeader::decode(&bytes).unwrap();
            assert_eq!((k, header.n()), (&key(header.n()), n as u64));
            (header.fence_token(), header.kind())
        })
        .collect()
}

/// How many requests an open sends before it makes its fence, in the store that `prepare` leaves.
fn calls_before_the_fence(prepare: impl FnOnce(&Arc<Net>)) -> u64 {
    let twin = Net::new();
    prepare(&twin);
    let before = twin.log().len();
    drop(open(&twin).unwrap());
    let sent = twin.log().split_off(before);
    let fence = |(op, k): &(Op, String)| *op == Op::PutIfAbsent && k.starts_with("wal/");
    sent.iter().position(fence).unwrap() as u64
}

fn place(net: &Net, n: u64, bytes: impl Into<Bytes>) {
    let _ = net.store.delete(&store_key(n));
    let made = net.store.put_if_absent(&store_key(n), bytes.into());
    assert_eq!(made.unwrap(), PutOutcome::Created);
}

fn has(db: &RemoteWriter, id: &str) -> bool {
    let snapshot = db.snapshot();
    snapshot.collection("c").unwrap().get(id).unwrap().is_some()
}

/// What is not committed is there after a reopen, in the order it was written, and a reader sees it once it is.
#[test]
fn what_is_in_the_log_is_replayed() {
    let net = Net::new();
    let mut db = with_collection(&net);
    log(&mut db, "a", "one", Durability::Fsync);
    log(&mut db, "b", "one", Durability::Fsync);
    db.commit().unwrap();
    log(&mut db, "a", "two", Durability::Fsync);
    db.put_batch(
        "c",
        &[doc("c", "one"), doc("d", "one two")],
        Durability::Async,
    )
    .unwrap();
    db.delete("c", "b", Durability::Fsync).unwrap();
    log(&mut db, "e", "one", Durability::Fsync);
    log(&mut db, "e", "two", Durability::Async);
    let before = shown(&db.snapshot());
    let follower = reader(&net);
    db.close().unwrap();

    let mut db = open(&net).unwrap();
    assert_eq!(shown(&db.snapshot()), before);
    // Its first commit flushed nothing, so the log is still needed.
    let manifest = reader(&net).manifest().clone();
    assert_eq!((manifest.seq(), manifest.wal_start()), (4, 3));
    follower.refresh().unwrap();
    let shown_to_readers = hits(&follower.snapshot(), "c", "one");
    assert_eq!(shown_to_readers.len(), 2, "a and b: {shown_to_readers:?}");

    log(&mut db, "f", "two", Durability::Fsync);
    let both = shown(&db.snapshot());
    drop(db);
    net.clock.advance(LEASE);
    // Replayed again, past a fence that is not its own.
    let mut db = open(&net).unwrap();
    assert_eq!(shown(&db.snapshot()), both);
    db.commit().unwrap();
    follower.refresh().unwrap();
    // The scores change: the memtable's statistics count what a later write replaced, a segment's do not.
    assert_eq!(shown(&follower.snapshot()), shown(&db.snapshot()));
    assert_eq!(shown(&db.snapshot())[0].1, both[0].1);
    let (records, fence) = (LogKind::Records, LogKind::Fence);
    let mut want = vec![(1, fence)];
    want.extend([(1, records); 7]);
    want.extend([(2, fence), (2, records), (3, fence)]);
    assert_eq!(owners(&net), want);
    assert_eq!(db.manifest().wal_start(), 11);
}

/// Writes of one call share an object, and so do the buffered ones before it.
#[test]
fn writes_that_arrive_together_share_an_object() {
    let net = Net::new();
    let mut db = with_collection(&net);
    put(&mut db, "a", "one");
    let docs: Vec<_> = (0..50).map(|n| doc(&format!("d{n}"), "one")).collect();
    let before = net.calls();
    db.put_batch("c", &docs, Durability::Fsync).unwrap();
    assert_eq!(net.calls() - before, 1);
    assert_eq!(owners(&net).len(), 2);
    drop(db);
    net.clock.advance(LEASE);
    assert_eq!(hits(&open(&net).unwrap().snapshot(), "c", "one").len(), 51);
}

/// The marks tell which writes are durable: a commit's, an `Fsync` one's, and an `Async` one's once it is answered.
#[test]
fn the_marks_follow_the_log() {
    let net = Net::new();
    let mut db = with_collection(&net);
    assert_eq!(db.wal_mark(), db.durable_mark());
    put(&mut db, "a", "one");
    let buffered = db.wal_mark();
    assert!(db.durable_mark() < buffered);
    log(&mut db, "b", "one", Durability::Fsync);
    assert!(db.wal_mark() > buffered);
    assert_eq!(db.wal_mark(), db.durable_mark());

    // The store does not answer yet.
    let synced = db.durable_mark();
    let (answer, waits) = mpsc::channel::<()>();
    net.stall(0, move || waits.recv().unwrap());
    log(&mut db, "c", "one", Durability::Async);
    let uploaded = db.wal_mark();
    assert_eq!(db.durable_mark(), synced);
    put(&mut db, "d", "one");
    answer.send(()).unwrap();
    while db.durable_mark() == synced {
        std::thread::yield_now();
    }
    assert_eq!(db.durable_mark(), uploaded, "d is still buffered");

    // The next one is appended while that is still under way: it waits, and then knows that the one before arrived.
    let (answer, waits) = mpsc::channel::<()>();
    net.stall(1, move || waits.recv().unwrap());
    log(&mut db, "x", "one", Durability::Async);
    let before = db.wal_mark();
    log(&mut db, "y", "one", Durability::Async);
    assert_eq!(db.durable_mark(), before, "x is there, y is not yet");
    answer.send(()).unwrap();
    while db.durable_mark() == before {
        std::thread::yield_now();
    }
    let uploaded = db.wal_mark();

    // The next upload does not take back what the one before it reached.
    let (answer, waits) = mpsc::channel::<()>();
    net.stall(0, move || waits.recv().unwrap());
    log(&mut db, "e", "one", Durability::Async);
    assert_eq!(db.durable_mark(), uploaded);
    answer.send(()).unwrap();
    put(&mut db, "f", "one");
    db.commit().unwrap();
    assert_eq!(db.wal_mark(), db.durable_mark());
}

/// One object at a time: the next one is sent once the one before it is answered.
#[test]
fn an_async_write_waits_for_the_one_before_it() {
    let net = Net::new();
    let mut db = with_collection(&net);
    let (answer, waits) = mpsc::channel::<()>();
    let sent = Arc::new(Mutex::new(false));
    let answered = sent.clone();
    net.stall(0, move || {
        waits.recv().unwrap();
        *answered.lock().unwrap() = true;
    });
    log(&mut db, "a", "one", Durability::Async);
    assert!(!*sent.lock().unwrap(), "it did not wait for its own");
    let before = net.calls();
    let releases = std::thread::spawn(move || answer.send(()).unwrap());
    log(&mut db, "b", "one", Durability::Async);
    assert!(*sent.lock().unwrap(), "it waited for the one before");
    releases.join().unwrap();
    db.close().unwrap();
    let creates: Vec<_> = net.log().split_off(usize::try_from(before).unwrap() - 1);
    let wal: Vec<_> = creates
        .iter()
        .filter(|(op, _)| *op == Op::PutIfAbsent)
        .collect();
    assert_eq!(
        wal,
        [&(Op::PutIfAbsent, key(1)), &(Op::PutIfAbsent, key(2))]
    );
    assert!(has(&open(&net).unwrap(), "b"), "the close waited for it");
}

/// An unclear answer is asked about again; the record is there once.
#[test]
fn an_unanswered_log_object_is_repeated() {
    for fate in [Fate::Dropped, Fate::AnswerLost, Fate::Late] {
        for durability in [Durability::Fsync, Durability::Async] {
            let net = Net::new();
            let mut db = with_collection(&net);
            net.fate(0, fate);
            log(&mut db, "a", "one", durability);
            log(&mut db, "b", "one", Durability::Fsync);
            net.land();
            db.close().unwrap();
            assert_eq!(owners(&net).len(), 3);
            let found = hits(&open(&net).unwrap().snapshot(), "c", "one");
            assert_eq!(found.len(), 2, "{fate:?} {durability:?}");
        }
    }
}

/// The budget ends first: whether the write happened is unknown, the writer stops, and the next one finds out.
#[test]
fn a_write_given_up_on_is_unknown_and_may_still_land() {
    for (fate, waits) in [
        (Fate::Late, 60),
        (Fate::AnswerLost, 60),
        (Fate::Dropped, 60),
    ]
    .into_iter()
    // The store's client may have sent it before it was refused.
    .chain([(Fate::Denied, 0), (Fate::Broken, 0)])
    {
        for durability in [Durability::Fsync, Durability::Async] {
            let ctx = format!("{fate:?} {durability:?}");
            let net = Net::new();
            let mut db = with_collection(&net);
            log(&mut db, "a", "one", Durability::Fsync);
            net.down(0, fate);
            let waited = stopwatch(&net);
            let wrote = db.put("c", &doc("b", "one"), durability);
            let error = if durability == Durability::Async {
                wrote.unwrap();
                while !db.is_poisoned() {
                    std::thread::yield_now();
                }
                // The next call is told, whichever it is.
                db.commit().unwrap_err()
            } else {
                wrote.unwrap_err()
            };
            assert!(
                matches!(&error, DatabaseError::WriteUnknown { object, source }
                    if *object == key(2) && matches!(**source, DatabaseError::Storage(_))),
                "{ctx}: {error:?}"
            );
            assert_eq!(waited(), Duration::from_secs(waits), "{ctx}");
            assert!(db.is_poisoned() && !error.is_corruption(), "{ctx}");
            net.up();
            let calls = net.calls();
            let refused = [
                db.put("c", &doc("c", "one"), Durability::Buffered),
                db.commit().map(drop),
                db.put_batch("c", &[], Durability::Fsync),
            ];
            for refused in refused {
                assert!(matches!(refused, Err(DatabaseError::Poisoned)), "{ctx}");
            }
            assert_eq!(net.calls(), calls, "{ctx}: nothing more was sent");
            db.close().unwrap();
            net.land();
            let db = open(&net).unwrap();
            let landed = matches!(fate, Fate::Late | Fate::AnswerLost);
            assert_eq!((has(&db, "a"), has(&db, "b")), (true, landed), "{ctx}");
        }
    }
}

/// The lease ends while an upload waits for its answer: what became of that one is asked, and the next one is not sent.
#[test]
fn a_lease_that_ends_between_two_uploads_ends_the_writer() {
    let net = Net::new();
    with_collection(&net).close().unwrap();
    let each_alone = DatabaseOptions {
        wal_chunk_target: 1,
        ..options()
    };
    // Shorter than the budget.
    let short = Duration::from_secs(30);
    let mut remote = remote(&net);
    remote.lease.duration = short;
    remote.lease.renew_every = short / 2;
    let mut db = RemoteWriter::open(net.clone(), each_alone, remote).unwrap();
    let clock = net.clock.clone();
    net.stall(0, move || clock.advance(short));
    net.fate(0, Fate::AnswerLost);
    let docs = [doc("a", "one"), doc("b", "one")];
    let error = db.put_batch("c", &docs, Durability::Fsync).unwrap_err();
    assert!(
        matches!(error, DatabaseError::Lease(LeaseError::Lost { .. })),
        "{error:?}"
    );
    assert!(db.is_poisoned());
    let seen = db.snapshot().collection("c").unwrap().get("a").unwrap();
    assert!(seen.is_none(), "a batch is not seen before it is durable");
    assert!(db.close().is_err(), "the lease was not its own any more");
    assert_eq!(net.keys("wal/").last(), Some(&key(2)));
    let db = open(&net).unwrap();
    assert_eq!((has(&db, "a"), has(&db, "b")), (true, false));
}

/// A close reports the failure of an `Async` write that nothing else did, and still gives the lease back.
#[test]
fn a_close_reports_a_failed_async_write() {
    let net = Net::new();
    let mut db = with_collection(&net);
    net.fate(0, Fate::Denied);
    log(&mut db, "a", "one", Durability::Async);
    let error = db.close().unwrap_err();
    assert!(
        matches!(error, DatabaseError::WriteUnknown { .. }),
        "{error:?}"
    );
    assert!(!has(&open(&net).unwrap(), "a"));
}

/// An upload that fails while the next one waits for it: the error names the one that failed, and nothing more is sent.
#[test]
fn a_failed_upload_ends_the_write_that_waits_for_it() {
    let net = Net::new();
    with_collection(&net).close().unwrap();
    let each_alone = DatabaseOptions {
        wal_chunk_target: 1,
        ..options()
    };
    let mut db = RemoteWriter::open(net.clone(), each_alone, remote(&net)).unwrap();
    net.fate(0, Fate::Denied);
    let calls = net.calls();
    let docs = [doc("a", "one"), doc("b", "one")];
    let error = db.put_batch("c", &docs, Durability::Async).unwrap_err();
    assert!(
        matches!(&error, DatabaseError::WriteUnknown { object, .. } if *object == key(2)),
        "{error:?}"
    );
    assert_eq!(net.calls() - calls, 1);
    assert!(db.is_poisoned());
}

/// A panic inside the store leaves no caller waiting: the outcome is unknown.
#[test]
fn a_store_that_panics_in_an_upload_ends_the_writer() {
    let net = Net::new();
    let mut db = with_collection(&net);
    net.fate(0, Fate::Panics);
    log(&mut db, "a", "one", Durability::Async);
    while !db.is_poisoned() {
        std::thread::yield_now();
    }
    let error = db.commit().unwrap_err();
    assert!(
        matches!(&error, DatabaseError::WriteUnknown { source, .. }
            if matches!(**source, DatabaseError::Internal { .. })),
        "{error:?}"
    );
}

/// Another writer that logged the same document: its object is not taken for this one's.
#[test]
fn an_equal_record_of_another_writer_is_not_ones_own() {
    let net = Net::new();
    let mut db = with_collection(&net);
    let twin = Net::new();
    log(
        &mut with_collection(&twin),
        "same",
        "one",
        Durability::Fsync,
    );
    let bytes = twin.store.get(&store_key(1)).unwrap();
    let chunk = LogObject::decode(&bytes).unwrap().chunk().unwrap();
    place(&net, 1, LogObject::records(2, 1, chunk).unwrap().encode());
    let error = db
        .put("c", &doc("same", "one"), Durability::Fsync)
        .unwrap_err();
    assert!(matches!(error, DatabaseError::Fenced { .. }), "{error:?}");
}

/// Another writer's object at the next key: this one is fenced, its write never happened, and it stops.
#[test]
fn a_log_key_taken_by_another_writer_fences_this_one() {
    for durability in [Durability::Fsync, Durability::Async] {
        let net = Net::new();
        let mut first = with_collection(&net);
        // Its own clock stands still, so it believes in its lease.
        let mut second = open_by(&net, &ahead(&net)).unwrap();
        log(&mut second, "same", "one", Durability::Fsync);
        let wrote = first.put("c", &doc("same", "one"), durability);
        let error = match durability {
            Durability::Async => {
                wrote.unwrap();
                while !first.is_poisoned() {
                    std::thread::yield_now();
                }
                first.merge_step().unwrap_err()
            }
            _ => wrote.unwrap_err(),
        };
        assert!(
            matches!(&error, DatabaseError::Fenced { object } if *object == key(1)),
            "{error:?}"
        );
        assert!(first.is_poisoned());
        // The second one goes on.
        log(&mut second, "b", "one", Durability::Fsync);
        second.commit().unwrap();
        assert_eq!(hits(&reader(&net).snapshot(), "c", "one").len(), 2);
    }
}

/// ADR-0082's "freed keys": the object landed, was replayed, flushed and deleted, and the repeated create makes it again.
/// The write is in a segment, so its acknowledgement is right, and the writer stops at the next key.
#[test]
fn a_freed_key_taken_again_does_no_harm() {
    let net = Net::new();
    let mut first = with_collection(&net);
    let other = net.clone();
    net.fate(0, Fate::AnswerLost);
    net.stall(1, move || {
        // The first one's clock stands still, so it believes in its lease.
        let mut second = open_by(&other, &ahead(&other)).unwrap();
        assert!(has(&second, "a"));
        log(&mut second, "b", "one", Durability::Fsync);
        second.commit().unwrap();
        other.sweep();
        assert_eq!(other.keys("wal/"), [key(0), key(2), key(3)]);
        second.close().unwrap();
    });
    // The store's client timed out before the create was asked about again.
    log(&mut first, "a", "one", Durability::Fsync);
    assert_eq!(net.keys("wal/").len(), 4, "made again");
    let lost = first.put("c", &doc("c", "one"), Durability::Fsync);
    assert!(
        matches!(&lost, Err(DatabaseError::Fenced { object }) if *object == key(2)),
        "{lost:?}"
    );
    let db = open(&net).unwrap();
    assert_eq!(hits(&db.snapshot(), "c", "one").len(), 2);
}

/// ADR-0082 step 3c: the key of a fence was free only because a later writer had deleted what was there. The listing
/// after the fence finds that writer.
#[test]
fn a_fence_at_a_freed_key_is_found_out() {
    let create = calls_before_the_fence(|net| with_collection(net).close().unwrap());
    let net = Net::new();
    let mut first = with_collection(&net);
    let (other, later) = (
        net.clone(),
        Arc::new(ManualClock::new(net.clock.now() + 2 * LEASE)),
    );
    net.stall(create, move || {
        log(&mut first, "a", "one", Durability::Fsync);
        let mut third = open_by(&other, &later).unwrap();
        third.commit().unwrap();
        other.sweep();
        assert_eq!(other.keys("wal/"), [key(0), key(2)]);
        third.close().unwrap();
    });
    let error = open_by(&net, &ahead(&net)).unwrap_err();
    assert_eq!(net.keys("wal/").len(), 3, "its fence was made");
    assert!(
        matches!(&error, DatabaseError::Fenced { object } if *object == key(2)),
        "{error:?}"
    );
    assert!(has(&open(&net).unwrap(), "a"));
}

/// An object that is not there: lost, if no later writer is to be seen. The log is never read past it.
#[test]
fn a_gap_in_the_log_is_corruption() {
    let logged = || {
        let net = Net::new();
        let mut db = with_collection(&net);
        for id in ["a", "b", "c"] {
            log(&mut db, id, "one", Durability::Fsync);
        }
        db.close().unwrap();
        net
    };
    // Not the newest one: nobody can tell that it was there.
    for n in [1, 2] {
        let net = logged();
        net.store.delete(&store_key(n)).unwrap();
        let error = open(&net).unwrap_err();
        assert!(
            matches!(&error, DatabaseError::MissingObject { object, .. } if *object == key(n)),
            "{n}: {error:?}"
        );
        assert!(error.is_corruption(), "{n}");
        // And it stays so, whatever the failed open left.
        assert!(open(&net).unwrap_err().is_corruption(), "{n}");
    }

    // The end of the log is gone, as far as the newest commit needs it: a fence there would hide what comes after it.
    let net = logged();
    let mut db = open(&net).unwrap();
    db.commit().unwrap();
    db.close().unwrap();
    assert_eq!(reader(&net).manifest().wal_start(), 5);
    for n in [4, 3] {
        net.store.delete(&store_key(n)).unwrap();
        let error = open(&net).unwrap_err();
        assert!(
            matches!(&error, DatabaseError::MissingObject { object, .. } if *object == key(4)),
            "{error:?}"
        );
        assert_eq!(net.keys("wal/").len() as u64, n, "no fence");
    }
}

/// A writer that finds an object gone while it replays looks for a later writer before it calls that corruption.
#[test]
fn an_object_that_a_later_writer_deleted_is_no_corruption() {
    let started = || {
        let net = Net::new();
        let mut db = with_collection(&net);
        log(&mut db, "a", "one", Durability::Fsync);
        log(&mut db, "b", "one", Durability::Fsync);
        db.close().unwrap();
        net
    };
    let reads = {
        let net = started();
        let before = net.log().len();
        open(&net).unwrap();
        let log = net.log().split_off(before);
        let is_read = |(op, k): &(Op, String)| *op == Op::Get && k.starts_with("wal/");
        let at = |(n, call)| is_read(call).then_some(n as u64);
        log.iter().enumerate().filter_map(at).collect::<Vec<_>>()
    };
    assert_eq!(reads.len(), 2);
    // The later writer shows in the log, and in its manifest alone.
    for (n, in_the_log) in reads.into_iter().flat_map(|n| [(n, true), (n, false)]) {
        let net = started();
        let other = net.clone();
        net.stall(n, move || {
            other.clock.advance(LEASE);
            let mut db = open(&other).unwrap();
            db.commit().unwrap();
            other.sweep();
            other.store.delete(&store_key(0)).unwrap();
            db.close().unwrap();
            if !in_the_log {
                other.store.delete(&store_key(4)).unwrap();
            }
        });
        let error = open(&net).unwrap_err();
        assert!(
            matches!(error, DatabaseError::Fenced { .. }),
            "call {n}: {error:?}"
        );
        if in_the_log {
            assert!(has(&open(&net).unwrap(), "b"));
        }
    }
}

/// Damage is named with its object, whether the open reads the header or the whole object.
#[test]
fn a_damaged_log_object_is_corruption() {
    let records = |n| {
        let net = Net::new();
        let mut db = with_collection(&net);
        log(&mut db, "a", "one", Durability::Fsync);
        let bytes = net.store.get(&store_key(1)).unwrap();
        let chunk = LogObject::decode(&bytes).unwrap().chunk().unwrap();
        LogObject::records(1, n, chunk).unwrap().encode()
    };
    let good = records(1);
    let mut flipped = good.clone();
    *flipped.last_mut().unwrap() ^= 1;
    let mut newer = good.clone();
    newer[4] = 2;
    let crc = persia_format::checksum::crc32c(&newer[..32]);
    newer[32..36].copy_from_slice(&crc.to_le_bytes());
    let cut = good[..20].to_vec();
    let long = vec![0; LogObject::MAX_LEN + 1];
    let cases = [
        ("another object's", records(2), true),
        ("a flipped bit", flipped, true),
        ("cut short", cut, true),
        ("empty", Vec::new(), true),
        ("too long", long, true),
        ("newer", newer, false),
    ];
    for (what, bytes, corrupt) in cases {
        // The newest object, whose header the fence follows, and one before it.
        for newest in [true, false] {
            let net = Net::new();
            let mut db = with_collection(&net);
            log(&mut db, "a", "one", Durability::Fsync);
            if !newest {
                log(&mut db, "b", "one", Durability::Fsync);
            }
            db.close().unwrap();
            place(&net, 1, bytes.clone());
            let error = open(&net).unwrap_err();
            assert!(
                matches!(&error, DatabaseError::LogObject { object, .. } if *object == key(1)),
                "{what}, newest {newest}: {error:?}"
            );
            assert_eq!(error.is_corruption(), corrupt, "{what}: {error:?}");
            let reads = net.log();
            let whole = reads.iter().any(|(op, k)| *op == Op::Get && *k == key(1));
            assert!(!(whole && what == "too long"), "not even downloaded");
        }
    }
}

/// A token above this writer's, in the newest object or at the key of its fence: a later writer's.
#[test]
fn a_later_writers_object_fences_an_open() {
    let net = Net::new();
    with_collection(&net).close().unwrap();
    place(&net, 1, LogObject::fence(9, 1).unwrap().encode());
    let error = open(&net).unwrap_err();
    assert!(
        matches!(&error, DatabaseError::Fenced { object } if *object == key(1)),
        "{error:?}"
    );
    assert_eq!(net.keys("wal/").len(), 2, "it wrote nothing to the log");

    // After its listing, at the key of its fence.
    let net = Net::new();
    with_collection(&net).close().unwrap();
    let calls = net.log().len();
    drop(open(&net).unwrap());
    let fence = net.log()[calls..]
        .iter()
        .position(|(op, k)| *op == Op::PutIfAbsent && k.starts_with("wal/"))
        .unwrap();
    net.clock.advance(LEASE);
    let other = net.clone();
    net.stall(fence as u64, move || {
        place(&other, 2, LogObject::fence(9, 2).unwrap().encode());
    });
    let error = open(&net).unwrap_err();
    assert!(
        matches!(&error, DatabaseError::Fenced { object } if *object == key(2)),
        "{error:?}"
    );

    // An equal token is another writer's too: the lease was deleted and made again.
    let net = Net::new();
    with_collection(&net).close().unwrap();
    place(&net, 1, LogObject::fence(2, 1).unwrap().encode());
    let error = open(&net).unwrap_err();
    assert!(matches!(error, DatabaseError::Fenced { .. }), "{error:?}");
}

/// An earlier writer that is still writing takes the key of the new one's fence: the next key is tried, and its object
/// is replayed.
#[test]
fn a_fence_goes_after_what_an_earlier_writer_still_logs() {
    let net = Net::new();
    let mut first = with_collection(&net);
    log(&mut first, "a", "one", Durability::Fsync);

    let calls = calls_before_the_fence(|twin| {
        let mut db = with_collection(twin);
        log(&mut db, "a", "one", Durability::Fsync);
        db.close().unwrap();
    });
    let first = Arc::new(Mutex::new(Some(first)));
    let writes = first.clone();
    net.stall(calls, move || {
        let mut first = writes.lock().unwrap();
        log(first.as_mut().unwrap(), "b", "one", Durability::Fsync);
    });
    let second = open_by(&net, &ahead(&net)).unwrap();
    assert!(has(&second, "b"));
    let (records, fence) = (LogKind::Records, LogKind::Fence);
    assert_eq!(
        owners(&net),
        [(1, fence), (1, records), (1, records), (2, fence)]
    );
    let first = first.lock().unwrap().take();
    let refused = first
        .unwrap()
        .put("c", &doc("c", "one"), Durability::Fsync)
        .unwrap_err();
    assert!(
        matches!(refused, DatabaseError::Fenced { .. }),
        "{refused:?}"
    );
}

/// No database is made over the log of another one.
#[test]
fn a_store_that_holds_a_log_is_no_new_database() {
    let net = Net::new();
    place(&net, 5, LogObject::fence(1, 5).unwrap().encode());
    let error = RemoteWriter::create(net.clone(), options(), remote(&net)).unwrap_err();
    assert!(matches!(error, DatabaseError::DatabaseExists), "{error:?}");
    assert_eq!(net.keys(""), [key(5)], "nothing was written");
}

/// A writer of a version without a log left `wal_start` at 0 and no object: its database opens, and has a log from then
/// on.
#[test]
fn a_database_made_without_a_log_opens() {
    let net = Net::new();
    create(&net).close().unwrap();
    net.store.delete(&store_key(0)).unwrap();
    assert_eq!(reader(&net).manifest().wal_start(), 0);
    let mut db = open(&net).unwrap();
    db.create_collection(schema("c")).unwrap();
    log(&mut db, "a", "one", Durability::Fsync);
    db.close().unwrap();
    assert!(has(&open(&net).unwrap(), "a"));
}

/// A commit takes `wal_start` past every object, and a merge leaves it where the log is still needed.
#[test]
fn wal_start_follows_the_commits() {
    let net = Net::new();
    let mut db = with_collection(&net);
    for id in ["a", "b"] {
        log(&mut db, id, "one", Durability::Fsync);
        db.commit().unwrap();
    }
    assert_eq!(db.manifest().wal_start(), 3);
    log(&mut db, "c", "one", Durability::Fsync);
    let merged = db.merge_step().unwrap();
    assert!(
        matches!(merged[..], [MergeOutcome::Committed { .. }]),
        "{merged:?}"
    );
    assert_eq!(db.manifest().wal_start(), 3, "c is in the log only");
    drop(db);
    net.clock.advance(LEASE);
    assert_eq!(hits(&open(&net).unwrap().snapshot(), "c", "one").len(), 3);
}

/// An open that cannot read the log fails, gives its lease back, and the next one has everything.
#[test]
fn an_open_that_fails_in_the_log_releases_the_lease() {
    let net = Net::new();
    let mut db = with_collection(&net);
    log(&mut db, "a", "one", Durability::Fsync);
    db.close().unwrap();
    let calls = net.calls();
    drop(open(&net).unwrap());
    let opening = net.calls() - calls;
    net.clock.advance(LEASE);
    // From the log's listing on: the header, the fence, the second listing and the reads.
    let first = net.log()[usize::try_from(calls).unwrap()..]
        .iter()
        .position(|(_, k)| k == "wal/")
        .unwrap() as u64;
    for n in first..opening {
        net.fate(n, Fate::Denied);
        let error = open(&net).unwrap_err();
        assert!(matches!(error, DatabaseError::Storage(_)), "{n}: {error:?}");
        assert!(has(&open(&net).unwrap(), "a"), "{n}");
        net.clock.advance(LEASE);
    }
}
