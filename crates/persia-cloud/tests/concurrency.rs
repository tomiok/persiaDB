//! Many threads sharing one `CloudStorage` (it is `Send + Sync`) over the in-memory stand-in for the provider
//! (ROADMAP 12.1.1; SPEC §10.1, §10.1.2): every call crosses the store's one I/O thread, and the results must match a
//! sequential model, `put_if_absent` must have exactly one winner, and a `put` must never be seen half-applied.
//! Seeded: each test prints its seed (`PERSIA_TEST_SEED` replays one).

#![allow(clippy::unwrap_used, clippy::indexing_slicing)]
// Helpers of these tests fail them by panicking, and seeded test data is cut to bytes on purpose.
#![allow(clippy::panic, clippy::cast_possible_truncation)]

mod common;

use std::collections::BTreeMap;
use std::sync::{Arc, Barrier};
use std::thread;
use std::time::Duration;

use bytes::Bytes;
use common::{Rng, bounded, seed};
use persia_cloud::{CloudOptions, CloudStorage};
use persia_storage::{CloudUrl, Error, ErrorKind, Key, KeyPrefix, PutOutcome, Storage};

const LIMIT: Duration = Duration::from_secs(120);

fn store() -> CloudStorage {
    CloudStorage::in_memory(
        &CloudUrl::parse("s3://bucket/apps/search").unwrap(),
        CloudOptions::new().jitter_seed(1),
    )
    .unwrap()
}

/// Each thread owns the keys under `t<i>/` and checks every answer against its own model as it goes; at the end a
/// listing of everything equals the union of the models. The key spaces are disjoint, so each model is exact while
/// the store serves all threads at once.
#[test]
fn many_threads_sharing_one_store_match_a_model() {
    const THREADS: usize = 8;
    const OPS: usize = 1500;
    let seed = seed("many_threads_sharing_one_store_match_a_model", 0x5EED_0001);
    let store = Arc::new(store());
    let models = bounded("8 threads x 1500 mixed calls", LIMIT, {
        let store = Arc::clone(&store);
        move || {
            let workers: Vec<_> = (0..THREADS)
                .map(|t| {
                    let store = Arc::clone(&store);
                    thread::spawn(move || run_model(&*store, t, seed, OPS))
                })
                .collect();
            workers
                .into_iter()
                .map(|w| w.join().unwrap())
                .collect::<Vec<_>>()
        }
    });
    let mut expected = BTreeMap::new();
    for model in models {
        expected.extend(model);
    }
    let listed: BTreeMap<String, u64> = store
        .list(&KeyPrefix::new("").unwrap())
        .unwrap()
        .into_iter()
        .map(|m| (m.key.as_str().to_owned(), m.size))
        .collect();
    let expected: BTreeMap<String, u64> = expected
        .into_iter()
        .map(|(k, v): (String, Vec<u8>)| (k, v.len() as u64))
        .collect();
    assert_eq!(listed, expected, "seed {seed}");
}

/// One thread's run: random calls on its own keys, each checked against the model. Returns the model.
fn run_model(store: &dyn Storage, t: usize, seed: u64, ops: usize) -> BTreeMap<String, Vec<u8>> {
    let mut rng = Rng::new(seed ^ (t as u64).wrapping_mul(0x9E37_79B9));
    let mut model: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    let dir = format!("t{t:02}");
    for op in 0..ops {
        let name = format!("{dir}/{}/k{}", rng.below(3), rng.below(12));
        let key = Key::new(name.clone()).unwrap();
        // Small payloads from a small alphabet, so a conditional create meets its own bytes now and then.
        let data = vec![b'a' + rng.below(3) as u8; rng.index(5)];
        let ctx = format!("seed {seed} thread {t} op {op} key {name}");
        match rng.below(8) {
            0 | 1 => {
                store.put(&key, Bytes::from(data.clone())).unwrap();
                model.insert(name, data);
            }
            2 => {
                let got = store
                    .put_if_absent(&key, Bytes::from(data.clone()))
                    .unwrap();
                let want = match model.get(&name) {
                    None => {
                        model.insert(name, data);
                        PutOutcome::Created
                    }
                    // SPEC §10.1: equal bytes resolve to Created.
                    Some(found) if *found == data => PutOutcome::Created,
                    Some(_) => PutOutcome::AlreadyExists,
                };
                assert_eq!(got, want, "{ctx}");
            }
            3 | 4 => match (store.get(&key), model.get(&name)) {
                (Ok(got), Some(want)) => assert_eq!(&got[..], &want[..], "{ctx}"),
                (Err(Error::NotFound { key: k }), None) => assert_eq!(k, key, "{ctx}"),
                (got, want) => panic!("{ctx}: got {got:?}, model {want:?}"),
            },
            5 => {
                store.delete(&key).unwrap();
                model.remove(&name);
            }
            6 => {
                // A range of an object, or NotFound.
                match model.get(&name) {
                    Some(want) if !want.is_empty() => {
                        let start = rng.below(want.len() as u64);
                        let end = start + 1 + rng.below(want.len() as u64 - start);
                        let got = store.get_range(&key, start..end).unwrap();
                        assert_eq!(&*got, &want[start as usize..end as usize], "{ctx}");
                    }
                    Some(_) => {
                        assert!(store.get_range(&key, 0..0).unwrap().is_empty(), "{ctx}");
                    }
                    None => {
                        let err = store.get_range(&key, 0..1).unwrap_err();
                        assert_eq!(err.kind(), ErrorKind::NotFound, "{ctx}: {err}");
                    }
                }
            }
            _ => {
                // A listing of the thread's own directory, or of one subdirectory, by plain byte prefix.
                let prefix = if rng.chance(50) {
                    format!("{dir}/")
                } else {
                    format!("{dir}/{}", rng.below(3))
                };
                let got: Vec<(String, u64)> = store
                    .list(&KeyPrefix::new(prefix.clone()).unwrap())
                    .unwrap()
                    .into_iter()
                    .map(|m| (m.key.as_str().to_owned(), m.size))
                    .collect();
                let want: Vec<(String, u64)> = model
                    .iter()
                    .filter(|(k, _)| k.starts_with(&prefix))
                    .map(|(k, v)| (k.clone(), v.len() as u64))
                    .collect();
                assert_eq!(got, want, "{ctx} prefix {prefix}");
            }
        }
    }
    model
}

/// Rounds of threads released together on one key, each with its own bytes: exactly one `Created`, the others
/// `AlreadyExists`, and the object holds the winner's bytes (SPEC §10.1, the commit primitive of §10.4). With equal
/// bytes, every thread sees `Created`.
#[test]
fn concurrent_put_if_absent_has_exactly_one_winner() {
    const THREADS: usize = 8;
    const ROUNDS: usize = 200;
    let seed = seed(
        "concurrent_put_if_absent_has_exactly_one_winner",
        0x5EED_0002,
    );
    let store = Arc::new(store());
    bounded("put_if_absent rounds", LIMIT, move || {
        let mut rng = Rng::new(seed);
        for round in 0..ROUNDS {
            let key = Key::new(format!("manifests/{round:020}.mf")).unwrap();
            let same = round % 10 == 9;
            let barrier = Arc::new(Barrier::new(THREADS));
            let salt = rng.next_u64();
            let workers: Vec<_> = (0..THREADS)
                .map(|t| {
                    let (store, key, barrier) =
                        (Arc::clone(&store), key.clone(), Arc::clone(&barrier));
                    let data = if same {
                        Bytes::from(format!("same-{salt}"))
                    } else {
                        Bytes::from(format!("writer-{t}-{salt}"))
                    };
                    thread::spawn(move || {
                        barrier.wait();
                        (store.put_if_absent(&key, data.clone()).unwrap(), data)
                    })
                })
                .collect();
            let outcomes: Vec<(PutOutcome, Bytes)> =
                workers.into_iter().map(|w| w.join().unwrap()).collect();
            let winners: Vec<&Bytes> = outcomes
                .iter()
                .filter(|(o, _)| *o == PutOutcome::Created)
                .map(|(_, d)| d)
                .collect();
            if same {
                assert_eq!(
                    winners.len(),
                    THREADS,
                    "seed {seed} round {round}: equal bytes all resolve to Created"
                );
            } else {
                assert_eq!(winners.len(), 1, "seed {seed} round {round}: {outcomes:?}");
                assert_eq!(
                    &store.get(&key).unwrap(),
                    winners[0],
                    "seed {seed} round {round}"
                );
            }
        }
    });
}

/// Writers replace one key with whole values of different lengths while readers read it: a reader sees `NotFound`
/// (before the first write, or after a delete) or exactly one writer's value, never a mix or a truncation
/// (SPEC §10.1: `put` is atomic).
#[test]
fn concurrent_puts_and_deletes_on_one_key_are_never_seen_half_applied() {
    const WRITERS: usize = 4;
    const READERS: usize = 4;
    const ITERS: usize = 300;
    let seed = seed(
        "concurrent_puts_and_deletes_on_one_key_are_never_seen_half_applied",
        0x5EED_0003,
    );
    let store = Arc::new(store());
    let key = Key::new("segments/c/00000000000000000000000000000001.seg").unwrap();
    bounded("writers and readers on one key", LIMIT, move || {
        // Writer `w`'s value: `64 KiB * (w + 1)` bytes, all `w`.
        let value = |w: usize| Bytes::from(vec![w as u8; 65_536 * (w + 1)]);
        let barrier = Arc::new(Barrier::new(WRITERS + READERS));
        let mut handles = Vec::new();
        for w in 0..WRITERS {
            let (store, key, barrier) = (Arc::clone(&store), key.clone(), Arc::clone(&barrier));
            let mut rng = Rng::new(seed ^ w as u64);
            handles.push(thread::spawn(move || {
                barrier.wait();
                for _ in 0..ITERS {
                    if rng.chance(10) {
                        store.delete(&key).unwrap();
                    } else {
                        store.put(&key, value(w)).unwrap();
                    }
                }
            }));
        }
        for r in 0..READERS {
            let (store, key, barrier) = (Arc::clone(&store), key.clone(), Arc::clone(&barrier));
            handles.push(thread::spawn(move || {
                barrier.wait();
                for i in 0..ITERS {
                    match store.get(&key) {
                        Ok(got) => {
                            let w = got[0] as usize;
                            assert!(
                                w < WRITERS,
                                "seed {seed} reader {r} read {i}: first byte {w}"
                            );
                            assert_eq!(
                                got.len(),
                                65_536 * (w + 1),
                                "seed {seed} reader {r} read {i}"
                            );
                            assert!(
                                got.iter().all(|b| *b as usize == w),
                                "seed {seed} reader {r} read {i}: mixed"
                            );
                        }
                        Err(Error::NotFound { .. }) => {}
                        Err(err) => panic!("seed {seed} reader {r} read {i}: {err}"),
                    }
                }
            }));
        }
        for h in handles {
            h.join().unwrap();
        }
    });
}
