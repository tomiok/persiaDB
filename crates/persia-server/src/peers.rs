//! The peers of a server that authenticates (SPEC §12.3 "What authentication bounds"; ROADMAP 13.0.52 and 13.0.53;
//! ADR-0080 items 12 and 13): which open connections have authenticated nothing yet, and how many calls in a row each
//! connection was refused for its credentials.
//!
//! The listener gives every connection a [`Peer`] at its accept, and [`Strangers`] holds the ones of the limit until
//! they authenticate or end. When `--max-connections` is held, the listener makes room for a new connection by
//! ending one of those ([`Strangers::make_room`]). So a table holds no more than the open connections, and nothing
//! is kept of a peer that has gone.

use std::collections::{BTreeMap, HashMap};
use std::net::{IpAddr, Ipv6Addr};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use tokio::sync::{OwnedSemaphorePermit, Semaphore, oneshot};

/// The calls in a row that one connection may have refused for its credentials before each further refusal on it
/// waits (SPEC §12.3): a client whose key was just replaced fails a few calls that were already on their way.
pub(crate) const REFUSALS_AT_ONCE: u64 = 16;

/// How long such a refusal waits (SPEC §12.3). Every call of the connection may wait at once, so it is one refusal a
/// second for each stream the connection may have open.
pub(crate) const REFUSAL_WAIT: Duration = Duration::from_secs(1);

/// Whose connection it is, for the choice of the one to end: an IPv4 address, also one mapped into IPv6, or the
/// first 64 bits of an IPv6 address, since a peer with one address of a /64 usually has all of them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct Origin(IpAddr);

impl Origin {
    fn of(address: IpAddr) -> Self {
        Self(match address.to_canonical() {
            IpAddr::V4(v4) => IpAddr::V4(v4),
            IpAddr::V6(v6) => IpAddr::V6(Ipv6Addr::from_bits(v6.to_bits() & (u128::MAX << 64))),
        })
    }
}

/// One open connection that has authenticated nothing.
#[derive(Debug)]
struct Stranger {
    origin: Origin,
    /// Ends the connection: it fails its next read or write.
    end: oneshot::Sender<()>,
}

#[derive(Debug, Default)]
struct Table {
    /// The place the next connection gets.
    next: u64,
    /// By their places, so the oldest first.
    open: BTreeMap<u64, Stranger>,
}

/// What a new connection finds at the limit.
#[derive(Debug)]
pub(crate) enum Room {
    /// A place that has come free meanwhile.
    Free(OwnedSemaphorePermit),
    /// A connection was ended: its place comes free with it.
    Coming,
    /// Every connection has authenticated.
    Full,
}

/// The open connections of the limit that have authenticated nothing.
#[derive(Debug, Default)]
pub(crate) struct Strangers(Mutex<Table>);

impl Strangers {
    /// The peer of a connection just accepted from `address`, and what tells the connection that it was replaced:
    /// an error there means that it never will be.
    pub(crate) fn admit(self: &Arc<Self>, address: IpAddr) -> (Arc<Peer>, oneshot::Receiver<()>) {
        let (end, ended) = oneshot::channel();
        let origin = Origin::of(address);
        let mut table = self.table();
        let place = table.next;
        // 2^64 accepts do not happen.
        table.next = place.wrapping_add(1);
        table.open.insert(place, Stranger { origin, end });
        drop(table);
        let peer = Peer {
            place: Some((place, Arc::clone(self))),
            ..Peer::default()
        };
        (Arc::new(peer), ended)
    }

    /// A free place of `gate`, or else ends one connection that has authenticated nothing: of the origin that holds
    /// the most of them, the oldest. Of two origins that hold as many, the one with the oldest connection.
    ///
    /// The gate is asked under the lock, where every place is also given back ([`Seat`]). Asked before it, a flood
    /// whose peers leave by themselves had given back most of its places by the time the table was read, and a client
    /// alone on its address held as many as the flood (12 to 14 places of 16 were free: found by the tests of part
    /// 41).
    ///
    /// It looks at every such connection: at most `--max-connections` of them.
    pub(crate) fn make_room(&self, gate: &Arc<Semaphore>) -> Room {
        let mut table = self.table();
        if let Ok(place) = Arc::clone(gate).try_acquire_owned() {
            return Room::Free(place);
        }
        loop {
            // How many each origin holds, and its oldest: the first that is met.
            let mut held: HashMap<Origin, (usize, u64)> = HashMap::new();
            for (place, stranger) in &table.open {
                held.entry(stranger.origin).or_insert((0, *place)).0 += 1;
            }
            let most = held
                .values()
                .max_by_key(|(count, oldest)| (*count, std::cmp::Reverse(*oldest)));
            let Some((_, oldest)) = most else {
                return Room::Full;
            };
            // A send that fails is a connection that is ending by itself, whose place comes free all the same: the
            // next one is asked.
            if let Some(stranger) = table.open.remove(oldest)
                && stranger.end.send(()).is_ok()
            {
                return Room::Coming;
            }
        }
    }

    /// The table. Nothing panics while it is held, and it is whole between any two of its changes.
    fn table(&self) -> MutexGuard<'_, Table> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// How many connections have authenticated nothing.
    #[cfg(test)]
    pub(crate) fn count(&self) -> usize {
        self.table().open.len()
    }
}

/// The peer of one connection. The connection holds it, and each of its calls. The default is the peer of a
/// connection that nothing replaces: one of the health checks' reserve.
#[derive(Debug, Default)]
pub(crate) struct Peer {
    /// Its place among the strangers, and the table: `None` for a connection that has none.
    place: Option<(u64, Arc<Strangers>)>,
    /// Set once the peer has authenticated, under the table's lock.
    proven: AtomicBool,
    /// The calls refused for their credentials since the last one that was not.
    refused: AtomicU64,
}

impl Peer {
    /// The peer authenticated: from here on nothing replaces its connection, and its refusals are counted from none
    /// again. Whether the connection is still its own: `false` is one that was replaced a moment before, which ends
    /// at its next read or write, so nothing may start on it.
    pub(crate) fn prove(&self) -> bool {
        self.refused.store(0, Ordering::Relaxed);
        let Some((place, strangers)) = &self.place else {
            return true;
        };
        if self.proven.load(Ordering::Acquire) {
            return true;
        }
        let mut table = strangers.table();
        if table.open.remove(place).is_some() {
            self.proven.store(true, Ordering::Release);
        }
        // Read under the lock: of two calls at once, one removed the place and both are the peer's.
        self.proven.load(Ordering::Acquire)
    }

    /// Counts a call that was refused for its credentials, and says whether its answer waits: it does after
    /// [`REFUSALS_AT_ONCE`] in a row.
    pub(crate) fn refuse(&self) -> bool {
        // 2^64 refusals do not happen.
        self.refused.fetch_add(1, Ordering::Relaxed) >= REFUSALS_AT_ONCE
    }

    /// The connection ended: it leaves the strangers and gives back its place of the limit, `permit`, at once for
    /// whoever holds the table's lock.
    fn leave(&self, permit: Option<OwnedSemaphorePermit>) {
        if let Some((place, strangers)) = &self.place {
            let mut table = strangers.table();
            table.open.remove(place);
            drop(permit);
        }
    }
}

/// The connection's own hold of its [`Peer`] and of its place of the limit: dropped with the connection, whatever
/// ended it, also when a call still holds the peer.
#[derive(Debug)]
pub(crate) struct Seat {
    peer: Arc<Peer>,
    permit: Option<OwnedSemaphorePermit>,
}

impl Seat {
    pub(crate) fn new(peer: Arc<Peer>, permit: Option<OwnedSemaphorePermit>) -> Self {
        Self { peer, permit }
    }

    pub(crate) fn peer(&self) -> &Arc<Peer> {
        &self.peer
    }
}

impl Drop for Seat {
    fn drop(&mut self) {
        self.peer.leave(self.permit.take());
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)] // Tests: inputs are fixed.

    use super::*;

    type Admitted = (Seat, oneshot::Receiver<()>);

    fn admitted(strangers: &Arc<Strangers>, address: &str) -> Admitted {
        let (peer, ended) = strangers.admit(address.parse().unwrap());
        (Seat::new(peer, None), ended)
    }

    /// Whether a new connection at the limit has one of the strangers ended.
    fn replaced(strangers: &Strangers) -> bool {
        let held = Arc::new(Semaphore::new(0));
        match strangers.make_room(&held) {
            Room::Coming => true,
            Room::Full => false,
            Room::Free(_) => panic!("no place is free"),
        }
    }

    /// Which of `peers` were told to end, by their index.
    fn ended(peers: &mut [Admitted]) -> Vec<usize> {
        let told =
            |(at, (_, ended)): (usize, &mut Admitted)| ended.try_recv().is_ok().then_some(at);
        peers.iter_mut().enumerate().filter_map(told).collect()
    }

    /// The oldest connection of the origin that holds the most, one a time: however many one origin opens, another
    /// keeps its own until both hold as many, and then the oldest of all goes.
    #[test]
    fn the_oldest_of_the_origin_that_holds_the_most_is_replaced() {
        let strangers = Arc::new(Strangers::default());
        // 0 is older than every connection of the origin that holds three.
        let mut peers: Vec<Admitted> = [
            "192.0.2.1",
            "198.51.100.7",
            "198.51.100.7",
            "192.0.2.2",
            "198.51.100.7",
        ]
        .map(|address| admitted(&strangers, address))
        .into();
        let mut order = Vec::new();
        while replaced(&strangers) {
            order.extend(ended(&mut peers));
        }
        // 1 and 2 of the three, then of three origins with one each the oldest: 0, 3, 4.
        assert_eq!(order, [1, 2, 0, 3, 4]);
        assert_eq!(strangers.count(), 0);
        assert!(!replaced(&strangers), "nobody is left");
    }

    /// A place that came free is taken before anyone is ended, and a connection gives its place back in one step with
    /// its leaving the table: whoever reads the table finds the place free or the connection counted.
    #[test]
    fn a_free_place_is_taken_before_anyone_is_ended() {
        let gate = Arc::new(Semaphore::new(2));
        let strangers = Arc::new(Strangers::default());
        let mut open = Vec::new();
        for address in ["192.0.2.1", "192.0.2.2"] {
            let place = Arc::clone(&gate).try_acquire_owned().unwrap();
            let (peer, ended) = strangers.admit(address.parse().unwrap());
            open.push((Seat::new(peer, Some(place)), ended));
        }
        // Another thread's drop of the second waits for the table, and has given nothing back until it has it.
        let table = strangers.table();
        let (seat, _) = open.pop().unwrap();
        let (starts, started) = std::sync::mpsc::channel();
        let leaving = std::thread::spawn(move || {
            starts.send(()).unwrap();
            drop(seat);
        });
        started.recv().unwrap();
        // Time for a drop that would not wait: a slow machine makes this check weaker, never wrong.
        let began = std::time::Instant::now();
        while began.elapsed() < Duration::from_millis(50) {
            assert_eq!((table.open.len(), gate.available_permits()), (2, 0));
            std::thread::yield_now();
        }
        drop(table);
        leaving.join().unwrap();
        assert_eq!((strangers.count(), gate.available_permits()), (1, 1));

        let Room::Free(place) = strangers.make_room(&gate) else {
            panic!("a place is free");
        };
        assert!(
            ended(&mut open).is_empty(),
            "one was ended beside a free place"
        );
        assert!(matches!(strangers.make_room(&gate), Room::Coming));
        assert_eq!(ended(&mut open), [0]);
        drop((place, open));
        assert_eq!((strangers.count(), gate.available_permits()), (0, 2));
    }

    /// An origin is an IPv4 address, the same one mapped into IPv6, or a /64 of IPv6.
    #[test]
    fn an_origin_is_an_address_or_an_ipv6_network_of_64_bits() {
        let of = |address: &str| Origin::of(address.parse().unwrap());
        assert_eq!(of("192.0.2.1"), of("::ffff:192.0.2.1"));
        assert_ne!(of("192.0.2.1"), of("192.0.2.2"));
        assert_ne!(of("::ffff:192.0.2.1"), of("::ffff:192.0.2.2"));
        assert_eq!(
            of("2001:db8:0:1::1"),
            of("2001:db8:0:1:ffff:ffff:ffff:ffff")
        );
        assert_ne!(of("2001:db8:0:1::1"), of("2001:db8:0:2::1"));
        assert_ne!(of("2001:db8:0:1::1"), of("2001:db9:0:1::1"));
    }

    /// A peer that authenticated is never replaced, and one that was replaced before it did is told so.
    #[test]
    fn a_peer_that_authenticated_is_never_replaced() {
        let strangers = Arc::new(Strangers::default());
        let mut peers = [
            admitted(&strangers, "192.0.2.1"),
            admitted(&strangers, "192.0.2.1"),
        ];
        assert!(peers[0].0.peer.prove());
        assert!(peers[0].0.peer.prove(), "every call after the first");
        assert_eq!(strangers.count(), 1);
        assert!(replaced(&strangers));
        assert_eq!(ended(&mut peers), [1]);
        assert!(
            !replaced(&strangers),
            "only the one that authenticated is left"
        );
        assert!(!peers[1].0.peer.prove(), "it authenticated too late");
        assert!(peers[0].0.peer.prove());
        // One of the reserve has no place, and authenticates.
        assert!(Peer::default().prove());
    }

    /// The place goes with the connection, also while a call still holds the peer, and one that ends by itself is
    /// passed over.
    #[test]
    fn a_connection_that_ended_holds_no_place() {
        let strangers = Arc::new(Strangers::default());
        let (seat, _ended) = admitted(&strangers, "192.0.2.1");
        let of_a_call = Arc::clone(&seat.peer);
        assert_eq!(strangers.count(), 1);
        drop(seat);
        assert_eq!(strangers.count(), 0);
        assert!(!of_a_call.prove());

        // Its receiver is gone and its place is not yet: the next one is ended in its stead.
        let (_leaving, told) = admitted(&strangers, "192.0.2.1");
        drop(told);
        let mut peers = [admitted(&strangers, "192.0.2.1")];
        assert!(replaced(&strangers));
        assert_eq!(ended(&mut peers), [0]);
    }

    /// Sixteen refusals in a row are answered at once and every further one waits, until a call authenticates.
    #[test]
    fn refusals_wait_after_sixteen_in_a_row() {
        let peer = Peer::default();
        for round in 0..2 {
            for n in 0..REFUSALS_AT_ONCE {
                assert!(!peer.refuse(), "round {round}, refusal {n}");
            }
            for _ in 0..3 {
                assert!(peer.refuse(), "round {round}");
            }
            assert!(peer.prove());
        }
        // The two numbers the SPEC states.
        assert_eq!(
            (REFUSALS_AT_ONCE, REFUSAL_WAIT),
            (16, Duration::from_secs(1))
        );
    }
}
