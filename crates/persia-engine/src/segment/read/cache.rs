//! Decoded blocks shared by every reader of a segment, and optionally of many segments (SPEC §10.6, ROADMAP 5.3.11):
//! a block is decoded, and its CRC checked, once while it stays cached, however many term lookups, posting lists,
//! columns and document fetches read it. A `keyword` column's decoded dictionary is kept the same way (ROADMAP 7.5.5).

use std::any::Any;
use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use super::super::SectionKind;

/// A cached item: which segment ([`super::Segment::open`] instance), section, and what of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct Key {
    segment: u64,
    kind: SectionKind,
    field: u32,
    item: Item,
}

/// What of a section an entry holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Item {
    /// Block `index`, decoded.
    Block(u32),
    /// A `keyword` column's dictionary, decoded and checked (ROADMAP 7.5.5).
    KeywordDictionary,
}

/// A cached value: a decoded block (`Vec<u8>`) or another decoded item.
type Value = Arc<dyn Any + Send + Sync>;

/// A cached entry, in its slot of the [`Order`].
#[derive(Debug)]
struct Entry {
    key: Key,
    value: Value,
    cost: u64,
    /// The slot of the entry used just before this one, or [`NIL`] if this is the least recently used.
    older: usize,
    /// The slot of the entry used just after this one, or [`NIL`] if this is the most recently used.
    newer: usize,
}

/// No slot: the end of the [`Order`].
const NIL: usize = usize::MAX;

/// The cached entries in the order of their last use (ROADMAP 15.2.39): a doubly linked list threaded through a slab
/// of slots, so a use moves its entry to the newest end in constant time, and eviction takes the oldest.
///
/// It replaces a queue of uses in which an entry used again left a stale item behind, dropped by a compaction pass
/// once the stale items outnumbered the live ones twice over: a pass looked every queued key up again, about three
/// times the cached entries, on whichever lookup triggered it (40–60 µs on one `term` query in 27 on the 200k index,
/// `docs/perf/2026-12-03-cache-order.md` §2). The list holds exactly the cached entries, so no lookup does more than
/// a few slots' work, however many entries are cached. The order of eviction is the queue's: least recently used
/// first (SPEC §10.6).
#[derive(Debug)]
struct Order {
    slots: Vec<Option<Entry>>,
    /// Empty slots, reused before the slab grows.
    free: Vec<usize>,
    oldest: usize,
    newest: usize,
}

impl Default for Order {
    fn default() -> Self {
        Self {
            slots: Vec::new(),
            free: Vec::new(),
            oldest: NIL,
            newest: NIL,
        }
    }
}

impl Order {
    /// The entries in the order, counted along it from the oldest (tests). A walk that would go on past every slot
    /// stops there, so a cycle counts more entries than there are slots.
    #[cfg(test)]
    fn len(&self) -> usize {
        let mut n = 0_usize;
        let mut slot = self.oldest;
        while n <= self.slots.len()
            && let Some(e) = self.slots.get(slot).and_then(Option::as_ref)
        {
            n = n.saturating_add(1);
            slot = e.newer;
        }
        n
    }

    fn get(&self, slot: usize) -> Option<&Entry> {
        #[cfg(test)]
        STEPS.with(|n| n.set(n.get().wrapping_add(1)));
        self.slots.get(slot)?.as_ref()
    }

    fn get_mut(&mut self, slot: usize) -> Option<&mut Entry> {
        #[cfg(test)]
        STEPS.with(|n| n.set(n.get().wrapping_add(1)));
        self.slots.get_mut(slot)?.as_mut()
    }

    /// Adds `entry` as the most recently used, and returns its slot.
    fn push(&mut self, mut entry: Entry) -> usize {
        entry.older = self.newest;
        entry.newer = NIL;
        // A free slot is always an empty slot of the slab; one that is not is dropped from the free list, so the
        // entry is never linked into a slot that does not hold it.
        let free = self
            .free
            .pop()
            .and_then(|slot| self.slots.get_mut(slot).map(|empty| (slot, empty)));
        let slot = if let Some((slot, empty)) = free {
            *empty = Some(entry);
            slot
        } else {
            self.slots.push(Some(entry));
            self.slots.len().saturating_sub(1)
        };
        self.attach_newest(slot);
        slot
    }

    /// Links `slot`, whose `older` already names the newest entry, at the newest end.
    fn attach_newest(&mut self, slot: usize) {
        match self.get_mut(self.newest) {
            Some(newest) => newest.newer = slot,
            None => self.oldest = slot,
        }
        self.newest = slot;
    }

    /// Takes `slot` out of the list, leaving its entry in place.
    fn detach(&mut self, slot: usize) {
        let Some(&Entry { older, newer, .. }) = self.get(slot) else {
            return;
        };
        match self.get_mut(older) {
            Some(e) => e.newer = newer,
            None => self.oldest = newer,
        }
        match self.get_mut(newer) {
            Some(e) => e.older = older,
            None => self.newest = older,
        }
    }

    /// Makes the entry in `slot` the most recently used.
    fn use_again(&mut self, slot: usize) {
        if slot == self.newest {
            return;
        }
        self.detach(slot);
        let newest = self.newest;
        if let Some(e) = self.get_mut(slot) {
            e.older = newest;
            e.newer = NIL;
        }
        self.attach_newest(slot);
    }

    /// Removes the entry in `slot`.
    fn remove(&mut self, slot: usize) -> Option<Entry> {
        self.get(slot)?;
        self.detach(slot);
        let entry = self.slots.get_mut(slot)?.take()?;
        self.free.push(slot);
        Some(entry)
    }

    /// Removes the least recently used entry.
    fn pop_oldest(&mut self) -> Option<Entry> {
        self.remove(self.oldest)
    }
}

/// The hasher of the cache's [`Key`]s (ROADMAP 15.2.38): a multiplicative hash of the key's integers, instead of
/// the standard library's keyed `SipHash`, which cost 1.9–2.2 % of the 200k `term` row's p99 query on its own (about
/// 66 lookups per query, each hashing its key at least once; `docs/perf/2026-12-03-skip-entries-cache.md` §2).
///
/// Resistance to chosen collisions (what a random `SipHash` key buys a map of user strings) is not needed here: the
/// engine makes every key, a segment instance number from a process counter, a section kind, a field id of the
/// schema and a block index below the count of a block table validated at open, and none is chosen by a request.
/// A crafted segment decides only its own block indices, `0..n` of its table, which this hash spreads: it can make
/// its own lookups no slower than a crafted file's block count already does, and the map holds at most the cache's
/// capacity of blocks whatever the keys.
#[derive(Debug, Clone, Copy, Default)]
struct KeyHasher(u64);

impl KeyHasher {
    /// An odd constant with its bits well spread: each multiply mixes the words so far into the high bits.
    const K: u64 = 0xf135_7aea_2e62_a9c5;

    #[inline]
    fn add(&mut self, word: u64) {
        self.0 = self.0.wrapping_add(word).wrapping_mul(Self::K);
    }
}

impl Hasher for KeyHasher {
    #[inline]
    fn write(&mut self, bytes: &[u8]) {
        // Not used by `Key`'s derived `Hash` (its fields are integers), but any byte string hashes.
        let (words, rest) = bytes.as_chunks::<8>();
        for w in words {
            self.add(u64::from_le_bytes(*w));
        }
        let mut last = [0_u8; 8];
        if let Some(head) = last.get_mut(..rest.len()) {
            head.copy_from_slice(rest);
        }
        self.add(u64::from_le_bytes(last) ^ u64::try_from(rest.len()).unwrap_or(0) << 56);
    }

    #[inline]
    fn write_u8(&mut self, i: u8) {
        self.add(u64::from(i));
    }

    #[inline]
    fn write_u16(&mut self, i: u16) {
        self.add(u64::from(i));
    }

    #[inline]
    fn write_u32(&mut self, i: u32) {
        self.add(u64::from(i));
    }

    #[inline]
    fn write_u64(&mut self, i: u64) {
        self.add(i);
    }

    #[inline]
    fn write_usize(&mut self, i: usize) {
        self.add(u64::try_from(i).unwrap_or(u64::MAX));
    }

    #[inline]
    fn write_isize(&mut self, i: isize) {
        self.add(u64::try_from(i.cast_unsigned()).unwrap_or(u64::MAX));
    }

    /// The state folded, multiplied and folded again, so every bit of every word reaches the low bits (where
    /// `hashbrown` takes a bucket) and the top 7 (its tag): the multiplies alone leave consecutive block indices an
    /// arithmetic progression in the bits a bucket reads.
    #[inline]
    fn finish(&self) -> u64 {
        #[cfg(test)]
        HASHES.with(|n| n.set(n.get().wrapping_add(1)));
        let x = self.0 ^ (self.0 >> 32);
        let x = x.wrapping_mul(Self::K);
        x ^ (x >> 29)
    }
}

type KeyHash = BuildHasherDefault<KeyHasher>;

#[derive(Debug, Default)]
struct State {
    /// The slot of each cached key's entry in `order`.
    blocks: HashMap<Key, usize, KeyHash>,
    order: Order,
    bytes: u64,
}

impl State {
    fn touch(&mut self, key: Key) -> Option<Value> {
        let slot = *self.blocks.get(&key)?;
        self.order.use_again(slot);
        self.order.get(slot).map(|e| Arc::clone(&e.value))
    }

    fn insert(&mut self, key: Key, value: Value, cost: u64, capacity: u64) {
        self.bytes = self.bytes.saturating_add(cost);
        // A key holds one entry: one replaced (an item decoded again) gives its bytes back. A key whose slot holds
        // no entry (never: the map and the order change together) takes a new one, as a key not cached does.
        let cached = self.blocks.get(&key).copied();
        if let Some(slot) = cached
            && let Some(old) = self.order.get_mut(slot)
        {
            self.bytes = self.bytes.saturating_sub(old.cost);
            old.value = value;
            old.cost = cost;
            self.order.use_again(slot);
        } else {
            let slot = self.order.push(Entry {
                key,
                value,
                cost,
                older: NIL,
                newer: NIL,
            });
            self.blocks.insert(key, slot);
        }
        while self.bytes > capacity {
            let Some(e) = self.order.pop_oldest() else {
                break;
            };
            self.blocks.remove(&e.key);
            self.bytes = self.bytes.saturating_sub(e.cost);
        }
    }
}

/// Counters of a [`BlockCache`], from [`BlockCache::stats`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CacheStats {
    /// Reads served from the cache (blocks and `keyword` dictionaries).
    pub hits: u64,
    /// Reads that decoded what they read.
    pub misses: u64,
    /// Entries cached now: blocks and `keyword` dictionaries.
    pub blocks: u64,
    /// Decoded bytes cached now.
    pub bytes: u64,
}

/// A least-recently-used cache of decoded section blocks, and of `keyword` column dictionaries (SPEC §10.6), bounded
/// in bytes.
///
/// Every open [`super::Segment`] reads its block-framed sections through one, which keeps at most its capacity, in
/// decoded bytes, for all the segments that use it: the process-wide [`BlockCache::shared`] (of
/// [`BlockCache::DEFAULT_CAPACITY`]) unless [`super::Segment::open_with_cache`] gives it another. A database opens
/// every segment with the cache of its options ([`crate::db::DatabaseOptions::block_cache`], by default one of its
/// own, ROADMAP 10.2.5). The embedded API gives each of its databases one of the size its open asked for
/// (`persia::OpenOptions::block_cache_bytes`); the server is to size its cache by its configuration (planned: ROADMAP
/// 11.4.7, which also decides whether its databases share one). Blocks are decoded outside the lock, so readers of
/// other blocks do not wait; two readers that miss the same block at once may both decode it, and one copy is kept.
///
/// Any capacity is valid. With 0 nothing is kept: every read decodes its block, and takes no lock to do so. The bytes
/// held are counted in `u64` with saturating arithmetic, so a capacity of `u64::MAX` only means that nothing is
/// evicted.
///
/// The capacity bounds what the cache keeps, not what readers hold. A reader keeps the framed block it is reading in
/// each stream it reads (a posting list up to four: postings, frequencies, skip entries and positions; a norms cursor
/// one), and that block stays alive after the cache evicts it. A column cursor keeps the framed block that holds its
/// column's block ends and the one that held the last FOR block it read, and possibly a copy of a FOR block that spans
/// two (at most 8 205 bytes), and once its reads of that FOR block are dense, its values decoded (8 KiB), outside the
/// cache (ROADMAP 15.2.15, 15.2.40).
///
/// ```
/// use std::sync::Arc;
/// use persia_engine::segment::BlockCache;
///
/// let cache = Arc::new(BlockCache::new(64 << 20)); // shared by the segments opened with it
/// assert_eq!(cache.capacity(), 64 << 20);
/// assert_eq!(cache.stats().blocks, 0);
/// ```
#[derive(Debug)]
pub struct BlockCache {
    capacity: u64,
    state: Mutex<State>,
    hits: AtomicU64,
    misses: AtomicU64,
}

impl Default for BlockCache {
    fn default() -> Self {
        Self::new(Self::DEFAULT_CAPACITY)
    }
}

impl BlockCache {
    /// The capacity of [`BlockCache::shared`], which segments opened with [`super::Segment::open`] share, and the
    /// default of a database's cache when none is given: 64 MiB, measured (ROADMAP 15.2.4, ADR-0070: on a
    /// 200k-document, 82 MB index it holds the decoded working set of the harness's `term` and `and` rows with every
    /// projection). The embedded API sizes a `Db`'s cache by its file's length with this as the floor (SPEC §10.6).
    pub const DEFAULT_CAPACITY: u64 = 64 << 20;

    /// The cache of [`BlockCache::DEFAULT_CAPACITY`] that every segment opened with [`super::Segment::open`] in this
    /// process shares, so however many segments it opens, the cache keeps at most that many decoded bytes for them.
    ///
    /// ```
    /// use std::sync::Arc;
    /// use persia_engine::segment::BlockCache;
    ///
    /// assert!(Arc::ptr_eq(&BlockCache::shared(), &BlockCache::shared()));
    /// assert_eq!(BlockCache::shared().capacity(), BlockCache::DEFAULT_CAPACITY);
    /// ```
    pub fn shared() -> Arc<Self> {
        static SHARED: OnceLock<Arc<BlockCache>> = OnceLock::new();
        Arc::clone(SHARED.get_or_init(|| Arc::new(Self::default())))
    }

    /// A cache that keeps at most `capacity` decoded bytes. A block larger than that is decoded on each read. With a
    /// capacity of 0 it keeps nothing, an empty block included.
    ///
    /// ```
    /// use persia_engine::segment::BlockCache;
    ///
    /// assert_eq!(BlockCache::new(0).capacity(), 0); // no cache: every read decodes its block
    /// assert_eq!(BlockCache::new(u64::MAX).capacity(), u64::MAX); // never evicts; nothing is reserved
    /// ```
    pub fn new(capacity: u64) -> Self {
        Self {
            capacity,
            state: Mutex::new(State::default()),
            hits: AtomicU64::new(0),
            misses: AtomicU64::new(0),
        }
    }

    /// Most decoded bytes it keeps.
    pub fn capacity(&self) -> u64 {
        self.capacity
    }

    /// Hits and misses so far, and what it holds now.
    pub fn stats(&self) -> CacheStats {
        let state = self.lock();
        CacheStats {
            hits: self.hits.load(Ordering::Relaxed),
            misses: self.misses.load(Ordering::Relaxed),
            blocks: u64::try_from(state.blocks.len()).unwrap_or(u64::MAX),
            bytes: state.bytes,
        }
    }

    /// Whether block `index` of section `(kind, field)` of segment instance `segment` is cached, without moving it
    /// in the order and without counting a hit or a miss: a read-ahead hint skips the blocks the cache holds
    /// (ROADMAP 15.2.49). Always false at capacity 0, which keeps nothing.
    pub(super) fn contains(
        &self,
        segment: u64,
        (kind, field, index): (SectionKind, u32, u32),
    ) -> bool {
        if self.capacity == 0 {
            return false;
        }
        let key = Key {
            segment,
            kind,
            field,
            item: Item::Block(index),
        };
        self.lock().blocks.contains_key(&key)
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        #[cfg(test)]
        LOCKS.with(|n| n.set(n.get().wrapping_add(1)));
        // The state stays usable whatever panicked while holding the lock: links are plain writes, and the only steps
        // that can panic (the slab, its free list or the map growing past `isize::MAX` bytes) leave at worst a slot or
        // some bytes unaccounted for, never a broken link.
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Block `index` of section `(kind, field)` of segment instance `segment`, decoded by `decode` on a miss.
    /// Inlined into every caller, as [`BlockCache::get_item`] is.
    #[allow(clippy::inline_always)] // Deliberate: see `get_item`.
    #[inline(always)]
    pub(super) fn get<E>(
        &self,
        segment: u64,
        (kind, field, index): (SectionKind, u32, u32),
        decode: impl FnOnce() -> Result<Vec<u8>, E>,
    ) -> Result<Arc<Vec<u8>>, E> {
        self.get_item(segment, (kind, field, Item::Block(index)), || {
            let block = decode()?;
            let cost = u64::try_from(block.capacity()).unwrap_or(u64::MAX);
            Ok((block, cost))
        })
    }

    /// Item `item` of section `(kind, field)` of segment instance `segment`, decoded by `decode` on a miss with what
    /// it costs in bytes. An item is always decoded as the same type, so a hit of another type (none) decodes again.
    ///
    /// In two parts (ROADMAP 15.2.56). This one is the hit, inlined into every caller whatever the compiler would
    /// choose: the lookup's counter, the test of the capacity, the lock, the call of [`State::touch`] (the compiler
    /// keeps that one a function of its own in the builds measured; nothing here makes it), the count of a hit and
    /// the cached item's return. The miss is [`BlockCache::miss`], never inlined. Left to the compiler, this
    /// function was compiled out of line once the read-ahead hints read through the same streams (ROADMAP 15.2.49),
    /// and the warm `sorted` row took 5 % more cycles for the same instructions. Inlining it is not all of that
    /// cost, which still follows where the code falls (`docs/perf/2026-12-06-first-pass-reads.md` §9.9, §9.10).
    #[allow(clippy::inline_always)] // Deliberate: see the paragraph above.
    #[inline(always)]
    pub(super) fn get_item<T: Any + Send + Sync, E>(
        &self,
        segment: u64,
        (kind, field, item): (SectionKind, u32, Item),
        decode: impl FnOnce() -> Result<(T, u64), E>,
    ) -> Result<Arc<T>, E> {
        crate::search::counters::bump(crate::search::counters::Counter::BlockCacheLookups);
        let key = Key {
            segment,
            kind,
            field,
            item,
        };
        // A capacity of 0 keeps nothing (SPEC §10.6): not an item that costs no byte either, which would fit. So
        // there is nothing to look up, and the read is a miss that does not take the lock.
        if self.capacity != 0 {
            let hit = self.lock().touch(key).and_then(|v| v.downcast::<T>().ok());
            if let Some(value) = hit {
                self.hits.fetch_add(1, Ordering::Relaxed);
                return Ok(value);
            }
        }
        self.miss(key, decode)
    }

    /// What [`BlockCache::get_item`] does when the cache does not hold `key` as a `T`: counts the miss, decodes the
    /// item and keeps it when it fits. Never inlined, so that a caller holds the lookup and one call.
    ///
    /// `#[cold]` is unconditional, and it is an assumption, not something every cache meets: it assumes a cache of
    /// non-zero capacity that is warm, where almost every read is a hit. A cache of capacity 0 takes this function
    /// on every read; a cold cache (a first pass), or one that evicted the item, on every read of an item it does
    /// not hold; and any cache on every read of an item larger than its capacity. Those reads pay the miss each
    /// time: a call into code the compiler places as unlikely, then the decode.
    #[cold]
    #[inline(never)]
    fn miss<T: Any + Send + Sync, E>(
        &self,
        key: Key,
        decode: impl FnOnce() -> Result<(T, u64), E>,
    ) -> Result<Arc<T>, E> {
        self.misses.fetch_add(1, Ordering::Relaxed);
        let (value, cost) = decode()?;
        let value = Arc::new(value);
        // A cache of capacity 0 keeps nothing, whatever the item costs, and takes no lock.
        if self.capacity == 0 || cost > self.capacity {
            return Ok(value);
        }
        let mut state = self.lock();
        // Another reader may have decoded it meanwhile: keep one copy.
        if let Some(cached) = state.touch(key).and_then(|v| v.downcast::<T>().ok()) {
            return Ok(cached);
        }
        let shared: Value = value.clone();
        state.insert(key, shared, cost, self.capacity);
        Ok(value)
    }

    /// Drops the blocks of segment instance `segment` (when it is dropped: nothing can read them again).
    pub(super) fn evict_segment(&self, segment: u64) {
        let mut guard = self.lock();
        let state = &mut *guard;
        let mut freed = 0_u64;
        state.blocks.retain(|key, slot| {
            let keep = key.segment != segment;
            if !keep && let Some(e) = state.order.remove(*slot) {
                freed = freed.saturating_add(e.cost);
            }
            keep
        });
        state.bytes = state.bytes.saturating_sub(freed);
    }
}

#[cfg(test)]
thread_local! {
    /// How often this thread took a cache's lock ([`BlockCache::lock`]; tests: a read of a cache of capacity 0 takes
    /// none). Per thread, so the tests run beside this one do not count.
    static LOCKS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
thread_local! {
    /// How many slots of an [`Order`] this thread read or wrote (tests: the work of one lookup is bounded,
    /// ROADMAP 15.2.39).
    static STEPS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
thread_local! {
    /// How many keys this thread hashed with [`KeyHasher`] (tests: a lookup hashes its key once, however many
    /// entries are cached, ROADMAP 15.2.39).
    static HASHES: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
mod tests {
    use super::*;

    /// How often this thread took a cache's lock so far.
    fn locks() -> u64 {
        LOCKS.with(std::cell::Cell::get)
    }

    fn get(cache: &BlockCache, segment: u64, index: u32, len: usize) -> Arc<Vec<u8>> {
        let key = (SectionKind::Postings, 1, index);
        cache
            .get(segment, key, || Ok::<_, ()>(vec![0; len]))
            .unwrap()
    }

    #[test]
    fn hits_after_a_miss() {
        let cache = BlockCache::new(1 << 10);
        let a = get(&cache, 0, 0, 100);
        let b = get(&cache, 0, 0, 100);
        assert!(Arc::ptr_eq(&a, &b));
        let s = cache.stats();
        assert_eq!((s.hits, s.misses, s.blocks), (1, 1, 1));
        assert!(s.bytes >= 100);
    }

    #[test]
    fn evicts_the_least_recently_used_within_capacity() {
        let cache = BlockCache::new(300);
        get(&cache, 0, 0, 100);
        get(&cache, 0, 1, 100);
        get(&cache, 0, 0, 100); // 0 is now the most recent
        get(&cache, 0, 2, 100);
        get(&cache, 0, 3, 100); // over capacity: evicts 1
        assert!(cache.stats().bytes <= 300);
        let misses = cache.stats().misses;
        get(&cache, 0, 0, 100);
        assert_eq!(cache.stats().misses, misses, "0 stayed");
        get(&cache, 0, 1, 100);
        assert_eq!(cache.stats().misses, misses + 1, "1 was evicted");
    }

    #[test]
    fn does_not_keep_a_block_larger_than_capacity() {
        let cache = BlockCache::new(10);
        get(&cache, 0, 0, 100);
        assert_eq!(cache.stats().blocks, 0);
    }

    #[test]
    fn keeps_segments_apart_and_evicts_one() {
        let cache = BlockCache::new(1 << 10);
        let a = get(&cache, 0, 0, 10);
        let b = get(&cache, 1, 0, 10);
        assert!(!Arc::ptr_eq(&a, &b));
        cache.evict_segment(0);
        let s = cache.stats();
        assert_eq!(s.blocks, 1);
        get(&cache, 1, 0, 10);
        assert_eq!(cache.stats().hits, 1);
    }

    #[test]
    fn order_stays_bounded_under_repeated_hits() {
        let cache = BlockCache::new(1 << 10);
        get(&cache, 0, 0, 10);
        for _ in 0..10_000 {
            get(&cache, 0, 0, 10);
        }
        assert!(cache.lock().order.len() <= 66);
    }

    #[test]
    fn two_readers_missing_one_block_keep_one_copy() {
        let cache = BlockCache::new(1 << 10);
        // Both readers are inside `decode` at once: both missed.
        let barrier = std::sync::Barrier::new(2);
        let blocks: Vec<Arc<Vec<u8>>> = std::thread::scope(|s| {
            let read = || {
                cache
                    .get(0, (SectionKind::Postings, 1, 0), || {
                        barrier.wait();
                        Ok::<_, ()>(vec![7; 100])
                    })
                    .unwrap()
            };
            let a = s.spawn(read);
            let b = s.spawn(read);
            vec![a.join().unwrap(), b.join().unwrap()]
        });
        assert_eq!(*blocks[0], *blocks[1]);
        // The reader that took the lock second found the first one's copy there and returns it, not its own.
        assert!(
            Arc::ptr_eq(&blocks[0], &blocks[1]),
            "both readers return the copy kept"
        );
        // Finding the other reader's copy under the lock is not a hit: both reads decoded.
        let stats = cache.stats();
        assert_eq!((stats.hits, stats.misses, stats.blocks), (0, 2, 1));
        assert_eq!(stats.bytes, u64::try_from(blocks[0].capacity()).unwrap());
        assert!(
            Arc::ptr_eq(&get(&cache, 0, 0, 100), &blocks[0])
                || Arc::ptr_eq(&get(&cache, 0, 0, 100), &blocks[1])
        );
    }

    /// An item decoded again under a key (its type not the one cached) replaces the entry, and the bytes count it
    /// once.
    #[test]
    fn a_replaced_entry_gives_its_bytes_back() {
        let cache = BlockCache::new(1 << 10);
        let key = (SectionKind::Columns, 1, Item::KeywordDictionary);
        let a = cache
            .get_item(0, key, || Ok::<_, ()>((7_u32, 100)))
            .unwrap();
        assert_eq!((*a, cache.stats().bytes), (7, 100));
        let b = cache.get_item(0, key, || Ok::<_, ()>((7_u64, 60))).unwrap();
        assert_eq!(*b, 7);
        let stats = cache.stats();
        assert_eq!((stats.blocks, stats.bytes), (1, 60));
        assert_eq!(
            (stats.hits, stats.misses),
            (0, 2),
            "an item cached as another type is a miss, not a hit"
        );
    }

    /// A block costs what it holds allocated, its capacity, not its length.
    #[test]
    fn a_block_costs_its_capacity() {
        let cache = BlockCache::new(1 << 10);
        let block = cache
            .get(0, (SectionKind::Postings, 1, 0), || {
                let mut block = Vec::with_capacity(64);
                block.push(0_u8);
                Ok::<_, ()>(block)
            })
            .unwrap();
        assert!(block.capacity() > block.len());
        assert_eq!(
            cache.stats().bytes,
            u64::try_from(block.capacity()).unwrap()
        );
    }

    #[test]
    fn a_decode_error_is_not_cached() {
        let cache = BlockCache::new(1 << 10);
        let key = (SectionKind::Postings, 1, 0);
        assert_eq!(cache.get(0, key, || Err::<Vec<u8>, _>(7)), Err(7));
        // A decode that fails is a miss that keeps nothing.
        let stats = cache.stats();
        assert_eq!((stats.hits, stats.misses, stats.blocks), (0, 1, 0));
    }

    /// How often a read takes the lock, which the split of the hit and the miss leaves as it was (ROADMAP 15.2.56):
    /// once to look its key up, and once more to keep what it decoded. An item larger than the capacity is not kept.
    #[test]
    fn a_read_locks_once_to_look_up_and_once_more_to_keep() {
        let cache = BlockCache::new(1 << 10);
        let taken = |index: u32, len: usize| {
            let before = locks();
            let block = get(&cache, 0, index, len);
            assert_eq!(block.len(), len);
            locks().wrapping_sub(before)
        };
        assert_eq!(taken(0, 100), 2, "a miss that keeps its block");
        assert_eq!(taken(0, 100), 1, "a hit");
        assert_eq!(taken(1, 2 << 10), 1, "a miss too large to keep");
        let stats = cache.stats();
        assert_eq!((stats.hits, stats.misses, stats.blocks), (1, 2, 1));
    }

    /// A capacity of 0 keeps nothing (SPEC §10.6), an item that costs no byte included (an empty block): every read
    /// decodes, and none is a hit.
    #[test]
    fn a_capacity_of_zero_keeps_nothing() {
        let cache = BlockCache::new(0);
        for (index, len) in [(0, 0), (1, 100)] {
            let a = get(&cache, 0, index, len);
            let b = get(&cache, 0, index, len);
            assert!(!Arc::ptr_eq(&a, &b), "a block of {len} bytes was kept");
        }
        let empty = (SectionKind::Columns, 1, Item::KeywordDictionary);
        for _ in 0..2 {
            cache
                .get_item(0, empty, || Ok::<_, ()>((7_u32, 0)))
                .unwrap();
        }
        let s = cache.stats();
        assert_eq!((s.hits, s.misses, s.blocks, s.bytes), (0, 6, 0, 0));
    }

    /// A cache of capacity 0 has nothing to look up, so its reads do not take the lock (ADR-0063, amended: the size
    /// for the least memory, whose readers would otherwise all queue on a lock that guards nothing). The lock's
    /// acquisitions on this thread are counted ([`LOCKS`]), so a read that takes it fails an assert here; a cache with
    /// a capacity takes it on each of the same reads, which shows that the count sees them.
    #[test]
    fn a_capacity_of_zero_reads_without_the_lock() {
        /// How often each read took `cache`'s lock: a block, an item, and a decode that fails.
        fn taken(cache: &BlockCache) -> [u64; 3] {
            let mut before = locks();
            let mut since = || {
                let now = locks();
                let taken = now.wrapping_sub(before);
                before = now;
                taken
            };
            let block = get(cache, 0, 0, 100);
            assert_eq!(block.len(), 100);
            let block = since();
            let key = (SectionKind::Columns, 1, Item::KeywordDictionary);
            let value = cache.get_item(0, key, || Ok::<_, ()>((7_u32, 4))).unwrap();
            assert_eq!(*value, 7);
            let item = since();
            // A failed decode is its error, and still a miss.
            let failed = cache.get(0, (SectionKind::Postings, 1, 1), || Err::<Vec<u8>, _>(7));
            assert_eq!(failed, Err(7));
            [block, item, since()]
        }
        let cache = BlockCache::new(0);
        assert_eq!(taken(&cache), [0; 3], "a read of a capacity of 0 locked");
        let s = cache.stats();
        assert_eq!((s.hits, s.misses, s.blocks, s.bytes), (0, 3, 0, 0));
        // The control: with a capacity, each of those reads looks its key up under the lock, and the two that decode
        // take it again to keep what they decoded.
        let kept = taken(&BlockCache::new(1 << 10));
        assert_eq!(
            kept,
            [2, 2, 1],
            "the count is not live, or a read locks more"
        );
    }

    /// ROADMAP 15.2.49: a probe finds what is cached without counting a hit or a miss, without moving anything and
    /// with one lock; a cache of capacity 0 holds nothing to find.
    #[test]
    fn a_probe_finds_what_is_cached_and_counts_nothing() {
        let cache = Arc::new(BlockCache::new(1 << 20));
        let key = |index| (SectionKind::Postings, 1, index);
        get(&cache, 7, 0, 100);
        get(&cache, 7, 0, 100);
        get(&cache, 7, 1, 100);
        get(&cache, 7, 2, 100);
        get(&cache, 7, 10, 100);
        get(&cache, 7, 11, 100);
        assert_eq!(cache.stats().misses, 5, "the cache counts every thread's");

        let before = (cache.stats(), locks());
        assert!(cache.contains(7, key(0)) && cache.contains(7, key(2)));
        assert!(!cache.contains(7, key(3)), "not cached");
        assert!(!cache.contains(8, key(0)), "another segment's");
        assert!(
            !cache.contains(7, (SectionKind::Freqs, 1, 0)),
            "another section's"
        );
        assert!(
            !cache.contains(7, (SectionKind::Postings, 2, 0)),
            "another field's"
        );
        assert_eq!(
            locks() - before.1,
            5 + 1,
            "one lock per probe (and one for the stats)"
        );
        assert_eq!(
            cache.stats(),
            before.0,
            "a probe is neither a hit nor a miss"
        );

        // A cache that keeps nothing holds nothing for a probe to find, and still counts its misses.
        let none = BlockCache::new(0);
        get(&none, 7, 0, 100);
        get(&none, 7, 0, 100);
        assert!(!none.contains(7, key(0)));
        assert_eq!(none.stats().misses, 2);
    }

    /// The largest capacity never evicts, and what it counts saturates instead of overflowing (SPEC §10.6).
    #[test]
    fn the_largest_capacity_never_evicts() {
        let cache = BlockCache::new(u64::MAX);
        // An item that costs as much as the whole capacity is kept, and the blocks after it still are.
        let all = (SectionKind::Columns, 1, Item::KeywordDictionary);
        cache
            .get_item(0, all, || Ok::<_, ()>((1_u8, u64::MAX)))
            .unwrap();
        for index in 0..10 {
            get(&cache, 0, index, 100);
        }
        let s = cache.stats();
        assert_eq!((s.misses, s.blocks, s.bytes), (11, 11, u64::MAX));
        for index in 0..10 {
            get(&cache, 0, index, 100);
        }
        assert_eq!(cache.stats().hits, 10, "nothing was evicted");
    }

    /// The cache's key hash (ROADMAP 15.2.38) tells keys apart and spreads a segment's consecutive block indices
    /// over `hashbrown`'s buckets (the low bits) and its tags (the top 7 bits) about as a random hash would: no
    /// two of 6 · 4 · 3 · 4 096 keys hash alike, and 4 096 consecutive blocks of one section fill most of 4 096
    /// buckets and all 128 tags.
    #[test]
    fn the_key_hash_spreads_consecutive_blocks() {
        use std::hash::BuildHasher;
        let hash = |segment, kind, field, index| {
            KeyHash::default().hash_one(Key {
                segment,
                kind,
                field,
                item: Item::Block(index),
            })
        };
        let kinds = [
            SectionKind::Postings,
            SectionKind::Freqs,
            SectionKind::Skip,
            SectionKind::Columns,
        ];
        let mut all = std::collections::HashSet::new();
        for segment in 0..6 {
            for kind in kinds {
                for field in 1..4 {
                    for index in 0..4096 {
                        assert!(all.insert(hash(segment, kind, field, index)));
                    }
                }
            }
        }
        let one: Vec<u64> = (0..4096)
            .map(|i| hash(3, SectionKind::Postings, 2, i))
            .collect();
        let buckets: std::collections::HashSet<u64> = one.iter().map(|h| h & 4095).collect();
        let tags: std::collections::HashSet<u64> = one.iter().map(|h| h >> 57).collect();
        // A random hash fills 1 − 1/e of the buckets, about 2 589.
        assert!(buckets.len() > 2400, "{} buckets of 4096", buckets.len());
        assert_eq!(tags.len(), 128);
        let dictionary = KeyHash::default().hash_one(Key {
            segment: 3,
            kind: SectionKind::Columns,
            field: 2,
            item: Item::KeywordDictionary,
        });
        assert!(!all.contains(&dictionary));
    }

    /// How many slots of an order this thread read or wrote so far.
    fn steps() -> u64 {
        STEPS.with(std::cell::Cell::get)
    }

    /// How many keys this thread hashed so far.
    fn hashes() -> u64 {
        HASHES.with(std::cell::Cell::get)
    }

    /// A lookup's work is bounded however many entries are cached (ROADMAP 15.2.39): a hit reads or writes at most
    /// six slots of the order (its own, its two neighbours and the newest) and hashes one key (its own), with 64
    /// entries cached and with 4 096, under the access pattern that cost the queue it replaces most (every hit on the
    /// least recently used entry, leaving a stale item each time, which a compaction pass then looked up again, key
    /// by key, all at once), and the order holds exactly the cached entries. What it counts is the order's slots
    /// and the keys hashed: a pass over the map that hashed nothing would not show here.
    #[test]
    fn a_lookup_does_bounded_work_however_many_entries_are_cached() {
        let mut most = Vec::new();
        for n in [64_u32, 4096] {
            let cache = BlockCache::new(u64::MAX);
            for index in 0..n {
                get(&cache, 0, index, 1);
            }
            let mut worst = (0, 0);
            // Three rounds oldest first, then one in a stride that is neither the oldest nor the newest.
            let indices = (0..3 * n).map(|i| i % n).chain((0..n).map(|i| i * 7 % n));
            for index in indices {
                let (slots, keys) = (steps(), hashes());
                get(&cache, 0, index, 1);
                worst.0 = worst.0.max(steps() - slots);
                worst.1 = worst.1.max(hashes() - keys);
                let state = cache.lock();
                assert_eq!(state.order.len(), state.blocks.len());
            }
            let stats = cache.stats();
            assert_eq!((stats.misses, stats.blocks), (u64::from(n), u64::from(n)));
            assert_eq!(cache.lock().order.len(), usize::try_from(n).unwrap());
            most.push(worst);
        }
        assert!(
            most.iter().all(|&(slots, keys)| slots <= 6 && keys == 1),
            "slots and keys hashed per lookup: {most:?}"
        );
        assert_eq!(most[0], most[1], "the work grew with the entries cached");
    }

    /// One read of the model test below, or a segment dropped.
    #[derive(Debug, Clone)]
    enum Op {
        Block {
            segment: u64,
            index: u32,
            len: usize,
        },
        Dictionary {
            segment: u64,
            wide: bool,
            cost: u64,
        },
        Evict {
            segment: u64,
        },
    }

    /// The model: `(segment, item, wide, cost)`, oldest first.
    #[derive(Default)]
    struct Model {
        order: Vec<(u64, Item, bool, u64)>,
        capacity: u64,
    }

    impl Model {
        /// One read: `true` if it is a hit.
        fn read(&mut self, segment: u64, item: Item, wide: bool, cost: u64) -> bool {
            if self.capacity == 0 {
                return false;
            }
            let at = self
                .order
                .iter()
                .position(|e| (e.0, e.1) == (segment, item));
            if let Some(at) = at {
                // A lookup of a cached key makes it the newest, whatever it holds.
                let e = self.order.remove(at);
                self.order.push(e);
                if e.2 == wide {
                    return true;
                }
            }
            if cost > self.capacity {
                return false;
            }
            if at.is_some() {
                self.order.pop();
            }
            self.order.push((segment, item, wide, cost));
            while self.bytes() > self.capacity {
                self.order.remove(0);
            }
            false
        }

        fn bytes(&self) -> u64 {
            self.order.iter().map(|e| e.3).sum()
        }
    }

    /// What the cache keeps, hits and evicts is a least-recently-used model's (SPEC §10.6), op for op: blocks of
    /// two segments, an item replaced by one of another type, a segment's entries dropped, and capacities from
    /// none to all.
    #[test]
    fn matches_a_least_recently_used_model() {
        use proptest::prelude::*;
        let op = prop_oneof![
            6 => (0..2_u64, 0..24_u32, 0..300_usize)
                .prop_map(|(segment, index, len)| Op::Block { segment, index, len }),
            2 => (0..2_u64, any::<bool>(), 0..300_u64)
                .prop_map(|(segment, wide, cost)| Op::Dictionary { segment, wide, cost }),
            1 => (0..2_u64).prop_map(|segment| Op::Evict { segment }),
        ];
        let capacity = prop_oneof![Just(0_u64), 0..2_000_u64, Just(u64::MAX)];
        proptest!(|(capacity in capacity, ops in prop::collection::vec(op, 0..200))| {
            let cache = BlockCache::new(capacity);
            let mut model = Model { capacity, ..Model::default() };
            for op in ops {
                let hits = cache.stats().hits;
                let hit = match op {
                    Op::Block { segment, index, len } => {
                        let block = get(&cache, segment, index, len);
                        let cost = u64::try_from(block.capacity()).unwrap();
                        model.read(segment, Item::Block(index), false, cost)
                    }
                    Op::Dictionary { segment, wide, cost } => {
                        let key = (SectionKind::Columns, 1, Item::KeywordDictionary);
                        if wide {
                            cache.get_item(segment, key, || Ok::<_, ()>((7_u64, cost))).unwrap();
                        } else {
                            cache.get_item(segment, key, || Ok::<_, ()>((7_u32, cost))).unwrap();
                        }
                        model.read(segment, Item::KeywordDictionary, wide, cost)
                    }
                    Op::Evict { segment } => {
                        cache.evict_segment(segment);
                        model.order.retain(|e| e.0 != segment);
                        false
                    }
                };
                let s = cache.stats();
                prop_assert_eq!(s.hits.checked_sub(hits), Some(u64::from(hit)));
                prop_assert_eq!(s.blocks, u64::try_from(model.order.len()).unwrap());
                prop_assert_eq!(s.bytes, model.bytes());
                prop_assert_eq!(cache.lock().order.len(), model.order.len());
            }
            // The order, oldest first, is the model's, and each entry's back link names the one before it, the
            // oldest's none, and the walk ends at the newest.
            let state = cache.lock();
            let mut keys = Vec::new();
            let (mut slot, mut before) = (state.order.oldest, NIL);
            while let Some(e) = state.order.slots.get(slot).and_then(Option::as_ref) {
                prop_assert_eq!(e.older, before);
                keys.push((e.key.segment, e.key.item));
                (before, slot) = (slot, e.newer);
            }
            prop_assert_eq!(before, state.order.newest);
            let expected: Vec<_> = model.order.iter().map(|e| (e.0, e.1)).collect();
            prop_assert_eq!(keys, expected);
        });
    }
}
