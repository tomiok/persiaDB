//! The lease on a clock that moves only when told (SPEC §11.3). The renewing thread has its own tests at the end: they
//! wait for its requests, never for a time.
#![allow(clippy::unwrap_used, clippy::panic)] // Tests: inputs are fixed.

use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::SystemTime;

use persia_storage::faulty::{Fault, FaultyStorage, Trigger};
use persia_storage::retry::ManualClock;
use persia_storage::{
    ByteSource, Capabilities, KeyPrefix, MemoryStorage, ObjectMeta, Result as StoreResult,
};

use super::*;

const SECOND: Duration = Duration::from_secs(1);

struct Scene {
    store: Arc<FaultyStorage<MemoryStorage>>,
    clock: Arc<ManualClock>,
}

impl Scene {
    fn new() -> Self {
        let start = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000);
        Self {
            store: Arc::new(FaultyStorage::new(MemoryStorage::new(), 1)),
            clock: Arc::new(ManualClock::new(start)),
        }
    }

    fn options(&self) -> LeaseOptions {
        LeaseOptions {
            clock: Arc::<ManualClock>::clone(&self.clock),
            ..LeaseOptions::default()
        }
    }

    fn take(&self, holder: u128, newest_token: u64) -> Result<Lease, LeaseError> {
        let store: Arc<dyn Storage> = Arc::<FaultyStorage<MemoryStorage>>::clone(&self.store);
        Lease::take(store, newest_token, holder, self.options())
    }

    fn stored(&self) -> LeaseRecord {
        let bytes = self.store.inner().get(&key()).unwrap();
        LeaseRecord::decode(&bytes).unwrap()
    }

    fn lose_answer_to_swap(&self, nth: u64) {
        let trigger = Trigger::Nth(Op::PutIfVersion, nth);
        self.store.inject(trigger, Fault::ResponseLost);
    }
}

fn key() -> Key {
    Key::new(LEASE_KEY).unwrap()
}

fn is_lost(result: &Result<(), LeaseError>, expected: &str) -> bool {
    match result {
        Err(LeaseError::Lost { why }) => *why == expected,
        _ => false,
    }
}

#[test]
fn the_first_open_creates_it_above_the_manifests_token() {
    let scene = Scene::new();
    let lease = scene.take(7, 4).unwrap();
    assert_eq!(lease.fence_token, 5);
    // 1000 s on the clock, and 30 s of lease.
    assert_eq!(
        scene.stored(),
        LeaseRecord::new(7, 5, 1, 1_030_000).unwrap()
    );
    lease.check().unwrap();
}

#[test]
fn a_held_lease_refuses_a_second_writer_until_its_end() {
    let scene = Scene::new();
    let _first = scene.take(1, 0).unwrap();
    scene.clock.advance(SECOND * 29);
    match scene.take(2, 0) {
        Err(LeaseError::Held { expires_in }) => assert_eq!(expires_in, SECOND),
        other => panic!("{:?}", other.map(|lease| lease.fence_token)),
    }
    assert_eq!(scene.stored().holder_id(), 1, "nothing written");
    scene.clock.advance(SECOND);
    let second = scene.take(2, 0).unwrap();
    assert_eq!(second.fence_token, 2);
    assert_eq!(scene.stored().renewal(), 2);
}

#[test]
fn the_token_is_above_the_leases_and_the_manifests() {
    for (manifest, expected) in [(0, 2), (1, 2), (2, 3), (90, 91)] {
        let scene = Scene::new();
        scene.take(1, 0).unwrap().release().unwrap();
        assert_eq!(scene.take(2, manifest).unwrap().fence_token, expected);
    }
}

#[test]
fn no_token_reaches_the_limit() {
    let scene = Scene::new();
    let last = scene.take(1, TOKEN_LIMIT - 2).unwrap();
    assert_eq!(last.fence_token, TOKEN_LIMIT - 1);
    last.release().unwrap();
    for newest in [0, TOKEN_LIMIT, u64::MAX] {
        assert!(matches!(
            scene.take(2, newest),
            Err(LeaseError::NoTokenLeft)
        ));
    }
}

#[test]
fn a_renewal_extends_it_and_no_two_versions_are_equal() {
    let scene = Scene::new();
    let lease = scene.take(1, 0).unwrap();
    let mut seen = vec![scene.stored().encode()];
    for _ in 0..3 {
        // The clock stands still between the last two: the counter alone tells them apart.
        lease.renew().unwrap();
        seen.push(scene.stored().encode());
    }
    seen.dedup();
    assert_eq!(seen.len(), 4);
    scene.clock.advance(SECOND * 20);
    lease.renew().unwrap();
    assert_eq!(scene.stored().expires_at(), 1_050_000);
    scene.clock.advance(SECOND * 29);
    lease.check().unwrap();
    scene.clock.advance(SECOND);
    assert!(is_lost(&lease.check(), LAPSED));
}

#[test]
fn a_lapsed_lease_is_never_renewed() {
    let scene = Scene::new();
    let lease = scene.take(1, 0).unwrap();
    scene.clock.advance(SECOND * 30);
    assert!(is_lost(&lease.renew(), LAPSED));
    assert_eq!(scene.stored().renewal(), 1, "no request was sent");
    assert!(is_lost(&lease.release(), LAPSED));
    assert!(is_lost(&lease.check(), LAPSED), "it stays lost");
}

#[test]
fn the_holders_view_ends_by_its_monotonic_clock() {
    let scene = Scene::new();
    let lease = scene.take(1, 0).unwrap();
    // The wall clock is set ahead an hour, then back: neither ends the lease for its holder.
    scene.clock.set(SystemTime::UNIX_EPOCH + SECOND * 4_600);
    lease.check().unwrap();
    scene.clock.set(SystemTime::UNIX_EPOCH);
    lease.check().unwrap();
    scene.clock.advance(SECOND * 30);
    assert!(is_lost(&lease.check(), LAPSED));
}

#[test]
fn a_renewal_slower_than_the_lease_comes_too_late() {
    let scene = Scene::new();
    let store = FaultyStorage::new(MemoryStorage::new(), 1)
        .with_clock(SharedClock(Arc::clone(&scene.clock)));
    store.inject(
        Trigger::Nth(Op::PutIfVersion, 1),
        Fault::Latency(SECOND * 30),
    );
    let lease = Lease::take(Arc::new(store), 0, 1, scene.options()).unwrap();
    assert!(is_lost(&lease.renew(), LAPSED));
    assert!(is_lost(&lease.check(), LAPSED));
}

/// The scene.s clock, for a store that sleeps on it.
struct SharedClock(Arc<ManualClock>);

impl Clock for SharedClock {
    fn sleep(&self, duration: Duration) {
        self.0.sleep(duration);
    }
}

#[test]
fn a_writer_whose_lease_was_taken_learns_it_at_its_next_renewal() {
    let scene = Scene::new();
    let first = scene.take(1, 0).unwrap();
    // Another machine's clock is a minute ahead: it takes a lease that has not ended here.
    let ahead = LeaseOptions {
        clock: Arc::new(ManualClock::new(
            SystemTime::UNIX_EPOCH + Duration::from_secs(1_060),
        )),
        ..LeaseOptions::default()
    };
    let store: Arc<dyn Storage> = Arc::<FaultyStorage<MemoryStorage>>::clone(&scene.store);
    let second = Lease::take(store, 0, 2, ahead).unwrap();
    assert_eq!(second.fence_token, 2);
    first.check().unwrap();
    assert!(is_lost(&first.renew(), TAKEN));
    assert!(is_lost(&first.check(), TAKEN));
    assert!(is_lost(&first.release(), TAKEN));
    assert_eq!(scene.stored().holder_id(), 2);
}

#[test]
fn a_renewal_without_an_answer_is_repeated_and_not_mistaken_for_a_loss() {
    let scene = Scene::new();
    let lease = scene.take(1, 0).unwrap();
    scene.lose_answer_to_swap(1);
    scene.clock.advance(SECOND * 10);
    assert!(matches!(lease.renew(), Err(LeaseError::Storage(_))));
    assert_eq!(scene.stored().renewal(), 2, "it was made");
    lease.check().unwrap();
    // The repeat has the same bytes, so the lease runs from when they were first sent.
    scene.clock.advance(SECOND * 2);
    lease.renew().unwrap();
    assert_eq!(scene.stored().renewal(), 2);
    scene.clock.advance(SECOND * 27);
    lease.check().unwrap();
    scene.clock.advance(SECOND);
    assert!(is_lost(&lease.check(), LAPSED));
}

#[test]
fn a_renewal_that_never_arrived_is_made_by_its_repeat() {
    let scene = Scene::new();
    let lease = scene.take(1, 0).unwrap();
    let trigger = Trigger::Nth(Op::PutIfVersion, 1);
    scene.store.inject(trigger, Fault::Transient);
    assert!(matches!(lease.renew(), Err(LeaseError::Storage(_))));
    assert_eq!(scene.stored().renewal(), 1);
    lease.renew().unwrap();
    lease.renew().unwrap();
    assert_eq!(scene.stored().renewal(), 3);
}

#[test]
fn a_release_lets_the_next_writer_in_at_once() {
    let scene = Scene::new();
    let first = scene.take(1, 0).unwrap();
    first.release().unwrap();
    assert!(first.check().is_err());
    let stored = scene.stored();
    assert_eq!((stored.expires_at(), stored.renewal()), (0, 2));
    assert_eq!(scene.take(2, 0).unwrap().fence_token, 2);
}

#[test]
fn a_release_settles_an_unanswered_renewal_first() {
    let scene = Scene::new();
    let lease = scene.take(1, 0).unwrap();
    scene.lose_answer_to_swap(1);
    assert!(lease.renew().is_err());
    lease.release().unwrap();
    let stored = scene.stored();
    assert_eq!((stored.expires_at(), stored.renewal()), (0, 3));
}

#[test]
fn a_take_resolves_a_race_for_the_first_lease() {
    // Both read "no lease"; the other one's create comes first.
    let scene = Scene::new();
    let other = scene.take(2, 0).unwrap();
    let racing = Arc::new(Hooked {
        inner: Arc::<FaultyStorage<MemoryStorage>>::clone(&scene.store),
        hide_lease_once: Mutex::new(true),
        swaps: Mutex::new(None),
    });
    let store: Arc<dyn Storage> = racing;
    assert!(matches!(
        Lease::take(store, 0, 1, scene.options()),
        Err(LeaseError::Held { .. })
    ));
    other.check().unwrap();
    assert_eq!(scene.stored().holder_id(), 2);
}

#[test]
fn a_damaged_lease_is_not_overwritten() {
    let scene = Scene::new();
    scene
        .store
        .put(&key(), Bytes::from_static(b"not a lease"))
        .unwrap();
    match scene.take(1, 0) {
        Err(LeaseError::Record(err)) => assert!(err.is_corruption()),
        other => panic!("{:?}", other.map(|lease| lease.fence_token)),
    }
    assert_eq!(scene.store.get(&key()).unwrap(), "not a lease");
}

#[test]
fn a_store_without_a_compare_and_swap_has_no_writer() {
    let dir = tempfile::tempdir().unwrap();
    let store = persia_storage::LocalStorage::open(dir.path()).unwrap();
    let taken = Lease::take(Arc::new(store), 0, 1, LeaseOptions::default());
    assert!(matches!(
        taken,
        Err(LeaseError::Unsupported {
            op: Op::PutIfVersion,
            ..
        })
    ));
}

#[test]
fn options_that_cannot_hold_a_lease_are_refused() {
    let scene = Scene::new();
    for (duration, renew_every) in [
        (SECOND, SECOND),
        (SECOND, Duration::ZERO),
        (Duration::from_hours(24) + SECOND, SECOND),
    ] {
        let options = LeaseOptions {
            duration,
            renew_every,
            ..scene.options()
        };
        let store = Arc::new(MemoryStorage::new());
        assert!(matches!(
            Lease::take(store, 0, 1, options),
            Err(LeaseError::Options)
        ));
    }
}

/// A store that says nothing of a lease once, or reports each swap's outcome before it returns.
struct Hooked {
    inner: Arc<FaultyStorage<MemoryStorage>>,
    hide_lease_once: Mutex<bool>,
    swaps: Mutex<Option<Sender<bool>>>,
}

impl Storage for Hooked {
    fn get_range(&self, key: &Key, range: std::ops::Range<u64>) -> StoreResult<ByteSource> {
        self.inner.get_range(key, range)
    }
    fn get(&self, key: &Key) -> StoreResult<Bytes> {
        self.inner.get(key)
    }
    fn put(&self, key: &Key, data: Bytes) -> StoreResult<()> {
        self.inner.put(key, data)
    }
    fn put_if_absent(&self, key: &Key, data: Bytes) -> StoreResult<PutOutcome> {
        self.inner.put_if_absent(key, data)
    }
    fn get_versioned(&self, key: &Key) -> StoreResult<(Bytes, ObjectVersion)> {
        if std::mem::take(&mut *lock(&self.hide_lease_once)) {
            return Err(Error::NotFound { key: key.clone() });
        }
        self.inner.get_versioned(key)
    }
    fn put_if_version(
        &self,
        key: &Key,
        data: Bytes,
        expected: &ObjectVersion,
    ) -> StoreResult<ObjectVersion> {
        let swapped = self.inner.put_if_version(key, data, expected);
        if let Some(swaps) = &*lock(&self.swaps) {
            // The test may have stopped listening.
            let _ = swaps.send(swapped.is_ok());
        }
        swapped
    }
    fn list(&self, prefix: &KeyPrefix) -> StoreResult<Vec<ObjectMeta>> {
        self.inner.list(prefix)
    }
    fn delete(&self, key: &Key) -> StoreResult<()> {
        self.inner.delete(key)
    }
    fn capabilities(&self) -> Capabilities {
        self.inner.capabilities()
    }
}

/// A held lease whose thread renews every few milliseconds, and the outcomes of its requests. Its clock stands still, so
/// a slow machine cannot end it.
fn kept(scene: &Scene) -> (WriterLease, Receiver<bool>) {
    let (send, receive) = channel();
    let store = Arc::new(Hooked {
        inner: Arc::<FaultyStorage<MemoryStorage>>::clone(&scene.store),
        hide_lease_once: Mutex::new(false),
        swaps: Mutex::new(Some(send)),
    });
    let options = LeaseOptions {
        renew_every: Duration::from_millis(5),
        ..scene.options()
    };
    (WriterLease::take(store, 0, 1, options).unwrap(), receive)
}

#[test]
fn the_thread_renews_until_the_release() {
    let scene = Scene::new();
    let (lease, swaps) = kept(&scene);
    for _ in 0..3 {
        assert!(swaps.recv().unwrap());
    }
    lease.check().unwrap();
    lease.release().unwrap();
    let stored = scene.stored();
    assert_eq!(stored.expires_at(), 0);
    assert!(stored.renewal() >= 5, "{stored:?}");
    // The thread has ended, and its store with it: the channel drains and closes.
    assert!(swaps.iter().all(|made| made));
}

#[test]
fn the_thread_tries_again_after_a_failure() {
    let scene = Scene::new();
    scene
        .store
        .inject(Trigger::Nth(Op::PutIfVersion, 2), Fault::Transient);
    let (lease, swaps) = kept(&scene);
    let made: Vec<bool> = swaps.iter().take(4).collect();
    assert_eq!(made, [true, false, true, true]);
    lease.check().unwrap();
}

#[test]
fn the_thread_stops_once_the_lease_is_lost() {
    let scene = Scene::new();
    let (lease, swaps) = kept(&scene);
    assert!(swaps.recv().unwrap());
    let theirs = LeaseRecord::new(9, 2, 1_000_000, u64::MAX).unwrap();
    scene.store.put(&key(), theirs.encode().into()).unwrap();
    assert!(swaps.iter().any(|made| !made));
    // The thread says so after the store answered it.
    while lease.check().is_ok() {
        std::thread::yield_now();
    }
    assert!(is_lost(&lease.release(), TAKEN));
    assert_eq!(scene.stored(), theirs, "nothing was written over it");
}

#[test]
fn a_drop_leaves_the_lease_to_end_by_itself() {
    let scene = Scene::new();
    let (lease, swaps) = kept(&scene);
    drop(lease);
    assert!(swaps.iter().all(|made| made));
    assert!(matches!(scene.take(2, 0), Err(LeaseError::Held { .. })));
    scene.clock.advance(SECOND * 30);
    assert_eq!(scene.take(2, 0).unwrap().fence_token, 2);
}
