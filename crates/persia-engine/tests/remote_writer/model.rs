//! ADR-0081's model, for commits and the log of ADR-0082 (ROADMAP 12.3.5): every request may be lost, late or overtaken
//! by another writer, at every point of a writer's life. What the log no longer needs is deleted after each commit, at
//! once and by the test: a late or interrupted deletion comes with ROADMAP 12.3.8. Each `Async` upload is waited for, so
//! that the requests have numbers; what overlaps one is tested in `log`.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};

use persia_engine::db::{DatabaseError, RemoteWriter};
use persia_engine::document::Value;
use persia_engine::lease::LeaseError;
use persia_engine::manifest::Manifest;
use persia_engine::segment::ReadError;
use persia_engine::wal::{Durability, LogHeader, LogKind};
use persia_storage::retry::{Clock, ManualClock};
use persia_storage::{ErrorKind, Key, Op, Storage};
use proptest::prelude::*;

use super::net::{Fate, Net};
use super::{LEASE, create, doc, open, open_by, options, reader, remote_by, schema};

/// What the writers were told: each write has a document of its own.
#[derive(Debug, Default)]
struct Told {
    /// Of a commit, an `Fsync` write, or an `Async` one whose mark became durable.
    durable: BTreeSet<String>,
    /// Failed before any object that holds it was made: it never appears.
    failed: BTreeSet<String>,
    unknown: BTreeSet<String>,
    /// Each write's place in the history: its writer's token, and how many writes were before it.
    places: BTreeMap<String, (u64, usize)>,
}

impl Told {
    /// Notes what became of write `id` and gives whether its writer may go on.
    #[track_caller]
    fn note(
        &mut self,
        net: &Net,
        id: &str,
        commits: bool,
        result: Result<(), DatabaseError>,
    ) -> bool {
        let go_on = result.is_ok();
        let said = match result {
            Ok(()) => &mut self.durable,
            Err(DatabaseError::CommitUnknown { .. } | DatabaseError::WriteUnknown { .. }) => {
                &mut self.unknown
            }
            Err(e) => {
                ends(&e);
                let logged = net.may_be_logged(id);
                // A write's only object is the one that failed.
                let refused = !commits
                    || matches!(&e, DatabaseError::Fenced { object } if object.starts_with("wal/"));
                assert!(!(refused && logged), "{id} is in the log: {e:?}");
                // A commit that failed after its records were logged.
                if logged {
                    &mut self.unknown
                } else {
                    &mut self.failed
                }
            }
        };
        said.insert(id.to_owned());
        go_on
    }

    fn place(&mut self, id: &str, db: &RemoteWriter) {
        let place = (db.fence_token(), self.places.len());
        self.places.insert(id.to_owned(), place);
    }
}

type Shared = Arc<Mutex<Told>>;

/// The errors a writer may end with. Any other, a missing object or corruption above all, is a broken protocol.
#[track_caller]
fn ends(e: &DatabaseError) {
    let expected = matches!(
        e,
        // A read that the store did not answer.
        DatabaseError::OpenSegment { source, .. } | DatabaseError::ReadSegment { source, .. }
            if matches!(source, ReadError::Store { kind: ErrorKind::Transient, .. })
    ) || matches!(
        e,
        DatabaseError::Fenced { .. }
            | DatabaseError::CommitUnknown { .. }
            | DatabaseError::WriteUnknown { .. }
            | DatabaseError::Lease(LeaseError::Held { .. } | LeaseError::Lost { .. })
    ) || matches!(
        e,
        DatabaseError::Storage(e) | DatabaseError::Lease(LeaseError::Storage(e))
            if e.kind() == ErrorKind::Transient
    );
    assert!(expected, "{e:?}");
}

/// Writes document `id`, and a new version of `shared`, and commits. Gives whether the writer may go on.
fn commit(net: &Net, db: &mut RemoteWriter, id: &str, told: &Shared) -> bool {
    told.lock().unwrap().place(id, db);
    let wrote = [doc(id, "own"), doc("shared", id)]
        .iter()
        .try_for_each(|d| db.put("c", d, Durability::Buffered))
        .and_then(|()| db.commit().map(drop));
    if wrote.is_ok() {
        net.sweep();
    }
    told.lock().unwrap().note(net, id, true, wrote)
}

/// [`commit`], with the log instead of a commit. Of an `Async` write it waits for what became of it, so that the
/// requests have the same numbers in each run.
fn log(net: &Net, db: &mut RemoteWriter, id: &str, durability: Durability, told: &Shared) -> bool {
    told.lock().unwrap().place(id, db);
    let docs = [doc(id, "own"), doc("shared", id)];
    let mut wrote = db.put_batch("c", &docs, durability);
    if wrote.is_ok() {
        let mark = db.wal_mark();
        while db.durable_mark() < mark && !db.is_poisoned() {
            std::thread::yield_now();
        }
        if db.is_poisoned() {
            wrote = Err(db.delete("c", "none", Durability::Buffered).unwrap_err());
        }
    }
    told.lock().unwrap().note(net, id, false, wrote)
}

/// Each object that any manifest in the store names is there, and no manifest has a lower token than one before it.
#[track_caller]
fn check_every_manifest(net: &Net, ctx: &str) {
    let there: BTreeSet<_> = net.keys("").into_iter().collect();
    let mut token = 0;
    for key in net.keys("manifests/") {
        let bytes = net.store.get(&Key::new(key.clone()).unwrap()).unwrap();
        let manifest = Manifest::decode(&bytes).unwrap();
        let its = manifest.fence_token();
        assert!(its >= token, "{ctx}: {key}: token {its} after {token}");
        token = its;
        for c in manifest.collections() {
            for s in c.segments() {
                let (name, id) = (c.name(), s.id);
                let segment = format!("segments/{name}/{id}.seg");
                let version = s.tombstones.as_ref().map(|t| t.version);
                let sidecar = version.map(|v| format!("tombstones/{name}/{id}.{v}.tomb"));
                for object in [Some(segment), sidecar].into_iter().flatten() {
                    assert!(there.contains(&object), "{ctx}: {key} names {object}");
                }
            }
        }
    }
}

/// From the newest commit's `wal_start` on, the log has no gap and no token below one before it, and it has a fence for
/// each writer that got that far.
#[track_caller]
fn check_the_log(net: &Net, wal_start: u64, ctx: &str) {
    let (mut token, mut due) = (0, None);
    for key in net.keys("wal/") {
        let bytes = net.store.get(&Key::new(key.clone()).unwrap()).unwrap();
        let header = LogHeader::decode(&bytes).unwrap();
        if header.n() < wal_start {
            continue;
        }
        assert_eq!(header.n(), due.unwrap_or(wal_start), "{ctx}: {key}");
        due = Some(header.n() + 1);
        let its = header.fence_token();
        assert!(its >= token, "{ctx}: {key}: token {its} after {token}");
        assert!(
            its == token || header.kind() == LogKind::Fence || due == Some(wal_start + 1),
            "{ctx}: {key}: a writer's first object is its fence"
        );
        token = its;
    }
}

/// Every late request lands; then a new writer sees every acknowledged write, and none reported as failed, and so does a
/// reader once that writer has committed.
#[track_caller]
fn check(net: &Arc<Net>, told: &Shared, ctx: &str) {
    net.up();
    net.land();
    // Also past the lease of a writer whose clock was ahead.
    net.clock.advance(4 * LEASE);
    check_every_manifest(net, ctx);
    let reader = reader(net);
    let before = reader.seq();
    check_the_log(net, reader.manifest().wal_start(), ctx);
    let mut writer = open(net).unwrap();
    let replayed = writer.snapshot();
    writer.commit().unwrap();
    reader.refresh().unwrap();
    assert!(reader.seq() > before, "{ctx}");
    let told = told.lock().unwrap();
    for snapshot in [replayed, reader.snapshot()] {
        let c = snapshot.collection("c").unwrap();
        for id in &told.durable {
            assert!(c.get(id).unwrap().is_some(), "{ctx}: {id} lost of {told:?}");
        }
        for id in &told.failed {
            assert!(
                c.get(id).unwrap().is_none(),
                "{ctx}: {id} failed, and is there: {told:?}"
            );
        }
        // One live copy, of a write that may have happened: no sidecar was lost or taken from another.
        let copies = super::hits(&snapshot, "c", "own").len();
        let present = told.durable.iter().chain(&told.unknown);
        let present = present.filter(|id| c.get(id).unwrap().is_some()).count();
        assert_eq!(copies, present, "{ctx}");
        // The newest acknowledged version, or one after it whose outcome nobody was told.
        let shared = c.get("shared").unwrap().unwrap();
        let Some((_, Value::String(newest))) = shared.fields().next() else {
            panic!("{ctx}: {shared:?}");
        };
        let place = told.places[newest];
        for id in &told.durable {
            assert!(told.places[id] <= place, "{ctx}: {newest} over {id}");
        }
    }
    // Everything is in segments now, each id once.
    let snapshot = reader.snapshot();
    let c = snapshot.collection("c").unwrap();
    let live: u64 = c
        .segments()
        .iter()
        .zip(c.tombstones())
        .map(|(s, t)| u64::from(s.doc_count()) - t.as_ref().map_or(0, |t| t.docids().len()))
        .sum();
    let all = super::hits(&snapshot, "c", "own").len() + 1;
    assert_eq!(
        usize::try_from(live).unwrap(),
        all,
        "{ctx}: an id is live twice"
    );
}

/// A writer's life: an open, which replays what the one before it left in the log, commits with sidecars, merges, and
/// writes to the log before and after a commit.
fn life(net: &Arc<Net>, name: &str, told: &Shared) {
    life_by(net, &net.clock, name, told);
}

/// [`life`] of a writer with a clock of its own.
fn life_by(net: &Arc<Net>, clock: &Arc<ManualClock>, name: &str, told: &Shared) {
    let mut db = match open_by(net, clock) {
        Ok(db) => db,
        Err(e) => return ends(&e),
    };
    let logs = [
        (Some(Durability::Fsync), "0.f"),
        (Some(Durability::Async), "1.a"),
        (None, ""),
    ];
    for (n, (durability, id)) in logs.into_iter().enumerate() {
        if let Some(durability) = durability
            && !log(net, &mut db, &format!("{name}{id}"), durability, told)
        {
            return;
        }
        if !commit(net, &mut db, &format!("{name}{n}.c"), told) {
            return;
        }
        // A merge of an unknown outcome leaves every document where it was or in the merged segment.
        if let Err(e) = db.merge_step() {
            return ends(&e);
        }
    }
    for (durability, id) in [(Durability::Fsync, "3.f"), (Durability::Async, "3.a")] {
        if !log(net, &mut db, &format!("{name}{id}"), durability, told) {
            return;
        }
    }
    if let Err(e) = db.close() {
        ends(&e);
    }
}

fn started() -> (Arc<Net>, Shared) {
    let net = Net::new();
    let told = Shared::default();
    let mut db = create(&net);
    db.create_collection(schema("c")).unwrap();
    assert!(commit(&net, &mut db, "first.c", &told));
    assert!(log(&net, &mut db, "first.f", Durability::Fsync, &told));
    db.close().unwrap();
    (net, told)
}

/// Runs `case` for each number, on a few threads.
fn each(numbers: impl IntoIterator<Item = u64>, case: impl Fn(u64) + Sync) {
    let numbers: Vec<_> = numbers.into_iter().collect();
    std::thread::scope(|scope| {
        for part in 0..4 {
            let (numbers, case) = (&numbers, &case);
            scope.spawn(move || {
                for n in numbers.iter().skip(part).step_by(4) {
                    case(*n);
                }
            });
        }
    });
}

/// The requests of a life that may land late.
fn writes_of_a_life() -> Vec<u64> {
    let (net, told) = started();
    let before = net.log().len();
    life(&net, "a", &told);
    let sent = net.log().split_off(before);
    let is_write = |op| matches!(op, Op::PutIfAbsent | Op::PutIfVersion);
    (0..)
        .zip(sent)
        .filter_map(|(n, (op, _))| is_write(op).then_some(n))
        .collect()
}

fn length_of_a_life() -> u64 {
    let (net, told) = started();
    let before = net.calls();
    life(&net, "a", &told);
    assert_eq!(told.lock().unwrap().durable.len(), 9);
    let calls = net.calls() - before;
    check(&net, &told, "no fault");
    calls
}

/// At every request of a writer's life: the writer stalls for longer than its lease, another one lives its whole life,
/// and the first goes on, its request sent now, or sent before and landing now or much later.
#[test]
fn a_writer_overtaken_at_any_request() {
    each(0..length_of_a_life(), |n| {
        for fate in [None, Some(Fate::Late), Some(Fate::AnswerLost)] {
            for lands_early in [false, true] {
                let (net, told) = started();
                let (other, heard) = (net.clone(), told.clone());
                if let Some(fate) = fate {
                    net.fate(n, fate);
                }
                net.stall(n + u64::from(fate == Some(Fate::Late)), move || {
                    other.clock.advance(LEASE);
                    if lands_early {
                        other.land();
                    }
                    life(&other, "b", &heard);
                });
                life(&net, "a", &told);
                check(
                    &net,
                    &told,
                    &format!("call {n}, {fate:?}, lands early: {lands_early}"),
                );
            }
        }
    });
}

/// The same with a writer whose own clock stood still, as on a suspended machine: it believes that it holds the lease, and
/// goes on with fresh requests.
#[test]
fn a_writer_overtaken_while_its_clock_stood_still() {
    for n in 0..length_of_a_life() {
        for fate in [None, Some(Fate::AnswerLost), Some(Fate::Late)] {
            let (net, told) = started();
            let (other, heard) = (net.clone(), told.clone());
            if let Some(fate) = fate {
                net.fate(n, fate);
            }
            net.stall(n + u64::from(fate == Some(Fate::Late)), move || {
                let ahead = Arc::new(ManualClock::new(other.clock.now() + LEASE));
                life_by(&other, &ahead, "b", &heard);
            });
            life(&net, "a", &told);
            check(&net, &told, &format!("call {n}, {fate:?}, its clock still"));
        }
    }
}

/// The last request of a writer that gave up, a create (of a fence too) or a lease's swap, lands at any request of the
/// next one's open and first writes.
#[test]
fn a_late_request_that_lands_at_any_request_of_the_next_writer() {
    each(writes_of_a_life(), |n| {
        for m in 0..30 {
            let (net, told) = started();
            net.down(n, Fate::Late);
            life(&net, "a", &told);
            net.up();
            net.clock.advance(LEASE);
            let landing = net.clone();
            net.stall(m, move || landing.land());
            life(&net, "b", &told);
            check(&net, &told, &format!("late from {n}, lands at {m}"));
        }
    });
}

/// At every request of a writer's life: the store goes away, its requests lost or late, and the writer gives up.
#[test]
fn a_store_that_goes_away_at_any_request() {
    for n in 0..length_of_a_life() {
        for fate in [Fate::Dropped, Fate::AnswerLost, Fate::Late] {
            let (net, told) = started();
            net.down(n, fate);
            life(&net, "a", &told);
            check(&net, &told, &format!("down from call {n}, {fate:?}"));
        }
    }
}

/// A new writer that commits again and again while it replays stalls at any request of that, and a later one, which
/// replays the same log, lives its whole life.
#[test]
fn a_replay_that_flushes_overtaken_at_any_request() {
    let started = || {
        let (net, told) = started();
        let mut db = open(&net).unwrap();
        for n in 0..3 {
            let durability = [Durability::Fsync, Durability::Async][n % 2];
            assert!(log(&net, &mut db, &format!("old{n}.f"), durability, &told));
        }
        db.close().unwrap();
        (net, told)
    };
    let replay = |net: &Arc<Net>| {
        let mut small = options();
        small.policy.flush.memtable_bytes = 1;
        RemoteWriter::open(net.clone(), small, remote_by(&net.clock))
    };
    let calls = {
        let (net, told) = started();
        let (calls, manifests) = (net.calls(), net.keys("manifests/").len());
        drop(replay(&net).unwrap());
        assert!(net.keys("manifests/").len() > manifests + 3, "it flushed");
        let calls = net.calls() - calls;
        check(&net, &told, "a replay that flushes");
        calls
    };
    for n in 0..calls {
        for fate in [None, Some(Fate::Late), Some(Fate::AnswerLost)] {
            let (net, told) = started();
            let (other, heard) = (net.clone(), told.clone());
            if let Some(fate) = fate {
                net.fate(n, fate);
            }
            net.stall(n + u64::from(fate == Some(Fate::Late)), move || {
                other.clock.advance(LEASE);
                life(&other, "b", &heard);
            });
            match replay(&net) {
                Ok(db) => drop(db),
                Err(e) => ends(&e),
            }
            check(&net, &told, &format!("call {n} of the replay, {fate:?}"));
        }
    }
}

fn fate() -> impl Strategy<Value = Fate> {
    prop_oneof![
        Just(Fate::Dropped),
        Just(Fate::AnswerLost),
        Just(Fate::Late)
    ]
}

/// One writer's life: the faults of its requests, whether late requests land before it opens, and the request at which
/// the next writer takes over.
type Life = (Vec<(u64, Fate)>, bool, Option<u64>);

fn lives(net: &Arc<Net>, mut rest: std::vec::IntoIter<(usize, Life)>, told: &Shared) {
    while let Some((i, (faults, lands, stall))) = rest.next() {
        net.up();
        net.clock.advance(LEASE);
        if lands {
            net.land();
        }
        for (n, fate) in faults {
            net.fate(n, fate);
        }
        let Some(n) = stall else {
            life(net, &format!("w{i}-"), told);
            continue;
        };
        let (other, heard) = (net.clone(), told.clone());
        let ran = Arc::new(Mutex::new(Some(rest)));
        let inner = ran.clone();
        net.stall(n, move || {
            let rest = inner.lock().unwrap().take().unwrap();
            let held = other.hold();
            lives(&other, rest, &heard);
            other.up();
            other.give_back(held);
        });
        life(net, &format!("w{i}-"), told);
        // The life ended before it stalled.
        net.up();
        let left = ran.lock().unwrap().take();
        match left {
            Some(left) => rest = left,
            None => return,
        }
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(if cfg!(feature = "slow") { 2000 } else { 64 }))]

    #[test]
    fn writers_in_any_order_lose_nothing(
        all in prop::collection::vec(
            (prop::collection::vec((0..60u64, fate()), 0..6), any::<bool>(), prop::option::of(0..60u64)),
            1..5,
        )
    ) {
        let (net, told) = started();
        let all: Vec<_> = all.into_iter().enumerate().collect();
        lives(&net, all.into_iter(), &told);
        check(&net, &told, "any order");
    }
}
