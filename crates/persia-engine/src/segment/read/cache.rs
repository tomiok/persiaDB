//! Decoded blocks shared by every reader of a segment, and optionally of many segments (SPEC §10.6, ROADMAP 5.3.11):
//! a block is decoded, and its CRC checked, once while it stays cached, however many term lookups, posting lists,
//! columns and document fetches read it. A `keyword` column's decoded dictionary is kept the same way (ROADMAP 7.5.5).

use std::any::Any;
use std::collections::{HashMap, VecDeque};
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

#[derive(Debug)]
struct Entry {
    value: Value,
    /// When it was last used; an [`State::order`] item with another tick is stale.
    tick: u64,
    cost: u64,
}

/// The hasher of the cache's [`Key`]s (ROADMAP 15.2.38): a multiplicative hash of the key's integers, instead of
/// the standard library's keyed `SipHash`, which cost 1.9–2.2 % of the 200k `term` row's p99 query on its own (about
/// 66 lookups per query, each hashing its key at least once, and the stale-entry compaction more;
/// `docs/perf/2026-12-03-skip-entries-cache.md` §2).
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
        let x = self.0 ^ (self.0 >> 32);
        let x = x.wrapping_mul(Self::K);
        x ^ (x >> 29)
    }
}

type KeyHash = BuildHasherDefault<KeyHasher>;

#[derive(Debug, Default)]
struct State {
    blocks: HashMap<Key, Entry, KeyHash>,
    /// Uses, oldest first: `(key, tick)`. A block used again is pushed again; the older item goes stale and is
    /// skipped when it reaches the front.
    order: VecDeque<(Key, u64)>,
    tick: u64,
    bytes: u64,
}

impl State {
    fn touch(&mut self, key: Key) -> Option<Value> {
        let tick = self.tick;
        let entry = self.blocks.get_mut(&key)?;
        entry.tick = tick;
        let value = Arc::clone(&entry.value);
        self.tick = tick.wrapping_add(1);
        self.order.push_back((key, tick));
        self.compact();
        Some(value)
    }

    fn insert(&mut self, key: Key, value: Value, cost: u64, capacity: u64) {
        let tick = self.tick;
        self.tick = tick.wrapping_add(1);
        self.bytes = self.bytes.saturating_add(cost);
        // A key holds one entry: one replaced (an item decoded again) gives its bytes back.
        if let Some(old) = self.blocks.insert(key, Entry { value, tick, cost }) {
            self.bytes = self.bytes.saturating_sub(old.cost);
        }
        self.order.push_back((key, tick));
        while self.bytes > capacity {
            let Some((key, tick)) = self.order.pop_front() else {
                break;
            };
            if self.blocks.get(&key).is_some_and(|e| e.tick == tick)
                && let Some(e) = self.blocks.remove(&key)
            {
                self.bytes = self.bytes.saturating_sub(e.cost);
            }
        }
        self.compact();
    }

    /// Drops the stale items once they outnumber the live ones, so `order` stays linear in the cached blocks.
    fn compact(&mut self) {
        if self.order.len() <= self.blocks.len().saturating_mul(2).saturating_add(64) {
            return;
        }
        let blocks = &self.blocks;
        self.order
            .retain(|(key, tick)| blocks.get(key).is_some_and(|e| e.tick == *tick));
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
/// one), and that block stays alive after the cache evicts it. Column cursors keep decoded FOR blocks of their own (at
/// most 8 KiB each) outside the cache.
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

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        #[cfg(test)]
        LOCKS.with(|n| n.set(n.get().wrapping_add(1)));
        // The state stays consistent whatever panicked while holding the lock: every update is a few plain writes.
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Block `index` of section `(kind, field)` of segment instance `segment`, decoded by `decode` on a miss.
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
    pub(super) fn get_item<T: Any + Send + Sync, E>(
        &self,
        segment: u64,
        (kind, field, item): (SectionKind, u32, Item),
        decode: impl FnOnce() -> Result<(T, u64), E>,
    ) -> Result<Arc<T>, E> {
        // A capacity of 0 keeps nothing (SPEC §10.6): not an item that costs no byte either, which would fit. So
        // there is nothing to look up, and the read is a miss that does not take the lock.
        if self.capacity == 0 {
            self.misses.fetch_add(1, Ordering::Relaxed);
            return decode().map(|(value, _)| Arc::new(value));
        }
        let key = Key {
            segment,
            kind,
            field,
            item,
        };
        let hit = self.lock().touch(key).and_then(|v| v.downcast::<T>().ok());
        if let Some(value) = hit {
            self.hits.fetch_add(1, Ordering::Relaxed);
            return Ok(value);
        }
        self.misses.fetch_add(1, Ordering::Relaxed);
        let (value, cost) = decode()?;
        let value = Arc::new(value);
        if cost > self.capacity {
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
        let mut state = self.lock();
        let mut freed = 0_u64;
        state.blocks.retain(|key, e| {
            let keep = key.segment != segment;
            if !keep {
                freed = freed.saturating_add(e.cost);
            }
            keep
        });
        state.bytes = state.bytes.saturating_sub(freed);
        state.order.retain(|(key, _)| key.segment != segment);
    }
}

#[cfg(test)]
thread_local! {
    /// How often this thread took a cache's lock ([`BlockCache::lock`]; tests: a read of a cache of capacity 0 takes
    /// none). Per thread, so the tests run beside this one do not count.
    static LOCKS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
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
        let stats = cache.stats();
        assert_eq!((stats.misses, stats.blocks), (2, 1));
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
    }

    #[test]
    fn a_decode_error_is_not_cached() {
        let cache = BlockCache::new(1 << 10);
        let key = (SectionKind::Postings, 1, 0);
        assert_eq!(cache.get(0, key, || Err::<Vec<u8>, _>(7)), Err(7));
        assert_eq!(cache.stats().blocks, 0);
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
        // The control: with a capacity, each of those reads looks its key up under the lock.
        let kept = taken(&BlockCache::new(1 << 10));
        assert!(
            kept.iter().all(|&n| n > 0),
            "the count is not live: {kept:?}"
        );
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
}
