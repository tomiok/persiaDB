//! ADR-0081's model, for commits (ROADMAP 12.3.5): every request may be lost, late or overtaken by another writer, at
//! every point of a writer's life.

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};

use persia_engine::db::{DatabaseError, RemoteWriter};
use persia_engine::wal::Durability;
use proptest::prelude::*;

use super::net::{Fate, Net};
use super::{LEASE, create, doc, open, reader, schema};

/// What the writers were told: each commit has a document of its own.
#[derive(Debug, Default)]
struct Told {
    committed: BTreeSet<String>,
    failed: BTreeSet<String>,
    unknown: BTreeSet<String>,
}

type Shared = Arc<Mutex<Told>>;

/// Writes document `id`, and a new version of `shared`, and commits. Gives whether the writer may go on.
fn commit(db: &mut RemoteWriter, id: &str, told: &Shared) -> bool {
    let wrote = [doc(id, "own"), doc("shared", id)]
        .iter()
        .try_for_each(|d| db.put("c", d, Durability::Buffered))
        .and_then(|()| db.commit());
    let mut told = told.lock().unwrap();
    let (said, go_on) = match wrote {
        Ok(_) => (&mut told.committed, true),
        Err(DatabaseError::CommitUnknown { .. }) => (&mut told.unknown, false),
        Err(
            DatabaseError::Fenced { .. }
            | DatabaseError::Storage(_)
            | DatabaseError::Lease(_)
            | DatabaseError::Poisoned,
        ) => (&mut told.failed, false),
        Err(e) => panic!("{id}: {e:?}"),
    };
    said.insert(id.to_owned());
    go_on
}

/// Every late request lands; then a reader and a new writer see every acknowledged commit, and none reported as failed.
#[track_caller]
fn check(net: &Arc<Net>, told: &Shared, ctx: &str) {
    net.up();
    net.land();
    net.clock.advance(LEASE);
    let reader = reader(net);
    let before = reader.seq();
    let writer = open(net).unwrap();
    reader.refresh().unwrap();
    assert!(reader.seq() > before, "{ctx}");
    let told = told.lock().unwrap();
    for snapshot in [writer.snapshot(), reader.snapshot()] {
        let c = snapshot.collection("c").unwrap();
        for id in &told.committed {
            assert!(c.get(id).unwrap().is_some(), "{ctx}: {id} lost of {told:?}");
        }
        for id in &told.failed {
            assert!(
                c.get(id).unwrap().is_none(),
                "{ctx}: {id} failed, and is there: {told:?}"
            );
        }
        // One live copy, of a commit that may have happened: no sidecar was lost or taken from another.
        let copies = super::hits(&snapshot, "c", "own").len();
        let present = told.committed.iter().chain(&told.unknown);
        let present = present.filter(|id| c.get(id).unwrap().is_some()).count();
        assert_eq!(copies, present, "{ctx}");
        let live: u64 = c
            .segments()
            .iter()
            .zip(c.tombstones())
            .map(|(s, t)| u64::from(s.doc_count()) - t.as_ref().map_or(0, |t| t.docids().len()))
            .sum();
        let shared = usize::from(c.get("shared").unwrap().is_some());
        assert_eq!(
            usize::try_from(live).unwrap(),
            present + shared,
            "{ctx}: an id is live twice"
        );
    }
}

/// A writer's life: an open, commits with sidecars, and a merge.
fn life(net: &Arc<Net>, name: &str, told: &Shared) {
    let Ok(mut db) = open(net) else { return };
    for n in 0..3 {
        if !commit(&mut db, &format!("{name}{n}"), told) {
            return;
        }
        // A merge of an unknown outcome leaves every document where it was or in the merged segment.
        if db.merge_step().is_err() {
            return;
        }
    }
    let _ = db.close();
}

fn started() -> (Arc<Net>, Shared) {
    let net = Net::new();
    let told = Shared::default();
    let mut db = create(&net);
    db.create_collection(schema("c")).unwrap();
    assert!(commit(&mut db, "first", &told));
    db.close().unwrap();
    (net, told)
}

fn length_of_a_life() -> u64 {
    let (net, told) = started();
    let before = net.calls();
    life(&net, "a", &told);
    assert_eq!(told.lock().unwrap().committed.len(), 4);
    let calls = net.calls() - before;
    check(&net, &told, "no fault");
    calls
}

/// At every request of a writer's life: the writer stalls for longer than its lease, another one lives its whole life,
/// and the first goes on, its request sent now, or sent before and landing now or much later.
#[test]
fn a_writer_overtaken_at_any_request() {
    for n in 0..length_of_a_life() {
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
    }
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
            lives(&other, rest, &heard);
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
            (prop::collection::vec((0..40u64, fate()), 0..6), any::<bool>(), prop::option::of(0..40u64)),
            1..5,
        )
    ) {
        let (net, told) = started();
        let all: Vec<_> = all.into_iter().enumerate().collect();
        lives(&net, all.into_iter(), &told);
        check(&net, &told, "any order");
    }
}
