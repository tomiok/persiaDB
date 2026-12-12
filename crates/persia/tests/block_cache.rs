//! The embedded API's block cache (ROADMAP 10.2.5; SPEC §10.6; ADR-0063 amended): `OpenOptions::block_cache_bytes`
//! and `Db::block_cache_stats`.
//!
//! Invariants:
//! 1. The size asked for is the cache's capacity, and what the cache holds never passes it. A size too small for the
//!    documents read evicts: reading them again misses again. The default keeps them: reading them again only hits.
//! 2. Every size opens (`InvalidArgument` for none). 0 keeps nothing: each read misses, and the documents read the
//!    same. `u64::MAX` never evicts.
//! 3. Each `Db` has a cache of its own, read-write or read-only, of the same file or of another: the reads of one
//!    move no counter of another, and each has the size its own open asked for.
//! 4. A read-only `Db` counts its reads, and a refresh keeps its cache: the size, and the counters, which go on from
//!    where they were, the reads after it counted in the same cache. A refresh adds nothing by reading nothing new,
//!    and never leaves a block in the cache twice: after one that took a commit, and the same reads, the cache holds
//!    what a reader opened on that commit holds. Whether a refresh that finds nothing new keeps the entries it had
//!    is not an invariant: today's refresh opens every segment again and so drops them (SPEC §10.6, ROADMAP 6.6.13),
//!    and the tests hold under that and under a refresh that keeps the segments it already has.
//! 5. The counters are the open's own: a database closed and opened again starts from an empty cache.
//!
//! The reads are `get`s of committed documents, each a few blocks of its segment. Nothing here depends on time or on
//! another thread: a read-only `Db` has no maintenance thread, and the read-write ones commit only when the test says
//! (`merge_threads(0)`, and their maintenance held).
#![cfg(feature = "test-hooks")]
#![allow(clippy::unwrap_used, clippy::panic, clippy::indexing_slicing)] // Tests: inputs are fixed.

use std::path::Path;

use persia::{BlockCacheStats, Collection, Db, Durability, OpenOptions};

/// How many documents a database here holds: about 400 KiB of stored text, so some 25 blocks of 16 KiB (SPEC §5.2).
const DOCS: usize = 600;
/// A cache of four blocks or so: far less than the documents read.
const TINY: u64 = 64 << 10;

fn text(i: usize) -> String {
    format!("document {i} {}", "padding ".repeat(60 + i % 37))
}

/// Read-write options that leave every commit to the test.
fn writing() -> OpenOptions {
    OpenOptions::new()
        .durability(Durability::Buffered)
        .merge_threads(0)
        .hold_maintenance(true)
}

/// [`DOCS`] documents in collection `c`, committed into one segment.
fn fill(db: &Db) -> Collection {
    let c = db
        .create_collection_json(
            r#"{"name": "c", "fields": {"t": {"type": "text", "stored": true}}}"#,
        )
        .unwrap();
    for i in 0..DOCS {
        c.put_json(&format!(r#"{{"id": "d{i}", "t": "{}"}}"#, text(i)))
            .unwrap();
    }
    db.commit().unwrap();
    c
}

/// A committed database at `path`, closed.
fn committed(path: &Path) {
    let db = writing().open(path).unwrap();
    fill(&db);
    db.close().unwrap();
}

/// Reads documents spread over the whole segment, checks each, and checks invariant 1's bound after each read.
fn read_all(db: &Db, c: &Collection) {
    for i in (0..DOCS).step_by(5) {
        let json = c.get_json(&format!("d{i}")).unwrap().unwrap();
        assert!(json.contains(&text(i)), "d{i}: {json}");
        let stats = db.block_cache_stats().unwrap();
        assert!(stats.bytes <= stats.capacity, "d{i}: {stats:?}");
    }
}

fn stats(db: &Db) -> BlockCacheStats {
    db.block_cache_stats().unwrap()
}

/// Invariant 1: a small size evicts, and the stats show it.
#[test]
fn a_tiny_cache_evicts_and_stays_within_its_size() {
    let dir = tempfile::tempdir().unwrap();
    let db = writing()
        .block_cache_bytes(TINY)
        .open(dir.path().join("app.persia"))
        .unwrap();
    let c = fill(&db);
    assert_eq!(stats(&db).capacity, TINY);
    read_all(&db, &c);
    let first = stats(&db);
    assert!(first.misses > 0 && first.entries > 0, "{first:?}");
    assert!(first.bytes > 0 && first.bytes <= TINY, "{first:?}");
    // The documents read decode to more than the cache holds, so it evicted, and reading them again decodes again.
    read_all(&db, &c);
    let second = stats(&db);
    assert!(second.misses > first.misses, "{first:?} -> {second:?}");
    assert!(second.bytes <= TINY, "{second:?}");
    // What it holds is bounded by its size, not by what was read: no more entries than after the first pass.
    assert!(second.entries <= first.entries, "{first:?} -> {second:?}");
    db.close().unwrap();
}

/// Invariant 1: the default size keeps what the same reads decode, so the size is what made the tiny cache evict.
#[test]
fn the_default_size_keeps_what_the_tiny_one_evicts() {
    let dir = tempfile::tempdir().unwrap();
    let db = writing().open(dir.path().join("app.persia")).unwrap();
    let c = fill(&db);
    assert_eq!(stats(&db).capacity, 64 << 20, "64 MiB by default");
    read_all(&db, &c);
    let first = stats(&db);
    assert!(
        first.bytes > TINY,
        "more than the tiny cache holds: {first:?}"
    );
    read_all(&db, &c);
    let second = stats(&db);
    assert_eq!(second.misses, first.misses, "nothing was evicted");
    assert!(second.hits > first.hits, "{first:?} -> {second:?}");
    assert_eq!((second.entries, second.bytes), (first.entries, first.bytes));
    db.close().unwrap();
}

/// Invariant 2: a size of 0 opens, read-write and read-only, keeps nothing, and reads the same documents.
#[test]
fn a_size_of_zero_keeps_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");
    let writer = writing().block_cache_bytes(0).open(&path).unwrap();
    let written = fill(&writer);
    let reader = OpenOptions::new()
        .read_only(true)
        .block_cache_bytes(0)
        .open(&path)
        .unwrap();
    let read = reader.collection("c").unwrap();
    for (db, c) in [(&writer, &written), (&reader, &read)] {
        assert_eq!(stats(db).capacity, 0);
        // Three passes of the same reads: every one decodes every block it reads, so each misses as often.
        let mut misses = vec![stats(db).misses];
        for _ in 0..3 {
            read_all(db, c);
            let now = stats(db);
            assert_eq!((now.hits, now.entries, now.bytes), (0, 0, 0), "{now:?}");
            misses.push(now.misses);
        }
        let pass = misses[1] - misses[0];
        assert!(pass > 0, "{misses:?}");
        assert_eq!(
            (misses[2] - misses[1], misses[3] - misses[2]),
            (pass, pass),
            "{misses:?}"
        );
    }
    reader.close().unwrap();
    writer.close().unwrap();
}

/// Invariant 2: the largest size opens and never evicts; nothing is reserved for it.
#[test]
fn the_largest_size_never_evicts() {
    let dir = tempfile::tempdir().unwrap();
    let db = writing()
        .block_cache_bytes(u64::MAX)
        .open(dir.path().join("app.persia"))
        .unwrap();
    let c = fill(&db);
    assert_eq!(stats(&db).capacity, u64::MAX);
    read_all(&db, &c);
    let first = stats(&db);
    read_all(&db, &c);
    let second = stats(&db);
    assert_eq!(second.misses, first.misses, "nothing was evicted");
    assert_eq!((second.entries, second.bytes), (first.entries, first.bytes));
    assert!(second.hits > first.hits);
    db.close().unwrap();
}

/// Invariant 3: two read-write databases of one process, of different sizes, count apart.
#[test]
fn two_dbs_of_one_process_do_not_share_a_cache() {
    let dir = tempfile::tempdir().unwrap();
    let one = writing()
        .block_cache_bytes(1 << 20)
        .open(dir.path().join("one.persia"))
        .unwrap();
    let two = writing()
        .block_cache_bytes(2 << 20)
        .open(dir.path().join("two.persia"))
        .unwrap();
    let (c1, c2) = (fill(&one), fill(&two));
    assert_eq!(stats(&one).capacity, 1 << 20);
    assert_eq!(stats(&two).capacity, 2 << 20);

    let idle = stats(&two);
    read_all(&one, &c1);
    let used = stats(&one);
    assert!(used.misses > 0 && used.bytes > 0, "{used:?}");
    assert_eq!(stats(&two), idle, "the other database's reads moved it");

    // And the other way, with the first's counters as they were.
    read_all(&two, &c2);
    assert!(stats(&two).misses > idle.misses);
    assert_eq!(stats(&one), used, "the other database's reads moved it");
    one.close().unwrap();
    two.close().unwrap();
}

/// Invariants 3 and 4: a read-only `Db` counts its own reads, in a cache of the size its open asked for, beside the
/// writer of the same file and another reader of it.
#[test]
fn a_read_only_db_counts_its_reads_in_its_own_cache() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");
    let writer = writing().open(&path).unwrap();
    let written = fill(&writer);
    let reading = OpenOptions::new().read_only(true);
    let reader = reading.clone().block_cache_bytes(TINY).open(&path).unwrap();
    let other = reading.block_cache_bytes(1 << 20).open(&path).unwrap();
    assert_eq!(stats(&reader).capacity, TINY);
    assert_eq!(stats(&other).capacity, 1 << 20);
    assert_eq!(stats(&writer).capacity, 64 << 20);

    let (writers, others, opened) = (stats(&writer), stats(&other), stats(&reader));
    let c = reader.collection("c").unwrap();
    read_all(&reader, &c);
    let first = stats(&reader);
    assert!(first.misses > opened.misses, "{opened:?} -> {first:?}");
    assert!(first.bytes > 0 && first.bytes <= TINY, "{first:?}");
    // Its size is the one it asked for: it evicts, as the tiny read-write one does.
    read_all(&reader, &c);
    assert!(stats(&reader).misses > first.misses);
    assert_eq!(
        stats(&writer),
        writers,
        "the reader's reads moved the writer's"
    );
    assert_eq!(
        stats(&other),
        others,
        "the reader's reads moved another reader's"
    );

    // The writer's reads are its own too.
    let readers = stats(&reader);
    read_all(&writer, &written);
    assert!(stats(&writer).misses > writers.misses);
    assert_eq!(stats(&reader), readers);
    reader.close().unwrap();
    other.close().unwrap();
    writer.close().unwrap();
}

/// Invariant 4: a refresh keeps the cache, whether it finds a commit or nothing. Its size stays, its counters go on,
/// and the reads after it are counted in it. What the cache holds is of the segments open now, each block once: a
/// refresh that finds nothing new adds nothing, and the same documents read again after it are held as they were
/// before it, not twice. After a refresh that took a commit, and the same reads, it holds what a reader opened on
/// that commit holds after them: the first segment's blocks once, and the new segment's.
///
/// Not asserted, on purpose: whether the reads right after a refresh hit or decode again. Today they decode again,
/// because the facade's refresh is a new read-only open swapped in, which replaces every segment and so drops the
/// entries of all of them, also when nothing changed (SPEC §10.6). That is the implementation and not the contract:
/// a refresh that keeps the segments it already has (ROADMAP 6.6.13) keeps their entries, and must pass this test
/// unchanged. So what the cache holds is compared only once the reads after a refresh have filled it again, when
/// both designs hold the same blocks.
///
/// What the test controls: the file (one writer, which commits when the test says), the reads (the same `get`s, of
/// the same documents, in the reader and in the reader it is compared with), and a cache that evicts nothing (4 MiB
/// for about 400 KiB of documents, checked: reading again misses nothing). Nothing is assumed of how large a segment
/// is beside another.
#[test]
fn a_refresh_keeps_the_cache_and_its_counters() {
    /// The counters of `later` go on from `earlier`'s, in a cache of the same size.
    fn goes_on(earlier: &BlockCacheStats, later: &BlockCacheStats) {
        assert_eq!(later.capacity, earlier.capacity, "the size of the open");
        assert!(
            later.hits >= earlier.hits && later.misses >= earlier.misses,
            "a refresh reset the counters: {earlier:?} -> {later:?}"
        );
        assert!(later.bytes <= later.capacity, "{later:?}");
    }
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");
    let writer = writing().open(&path).unwrap();
    let written = fill(&writer);
    let reader = OpenOptions::new()
        .read_only(true)
        .block_cache_bytes(4 << 20)
        .open(&path)
        .unwrap();
    let c = reader.collection("c").unwrap();
    read_all(&reader, &c);
    read_all(&reader, &c);
    let before = stats(&reader);
    assert_eq!(before.capacity, 4 << 20);
    assert!(
        before.hits > 0 && before.misses > 0 && before.entries > 0,
        "{before:?}"
    );

    // A refresh that finds nothing new.
    reader.refresh().unwrap();
    let idle = stats(&reader);
    goes_on(&before, &idle);
    // Nothing new was committed, so the refresh had nothing new to read into the cache: it holds no more than
    // before (today less: the entries of the segment opened again are gone).
    assert!(
        idle.entries <= before.entries && idle.bytes <= before.bytes,
        "{before:?} -> {idle:?}"
    );
    read_all(&reader, &c);
    let again = stats(&reader);
    goes_on(&idle, &again);
    // The reads after the refresh went through this cache, as hits or as misses: a refresh that opened its
    // segments through another cache would leave these counters where they were.
    assert!(
        again.hits + again.misses > idle.hits + idle.misses,
        "{idle:?} -> {again:?}"
    );
    assert_eq!(
        (again.entries, again.bytes),
        (before.entries, before.bytes),
        "the blocks of the documents read, once"
    );

    // One that takes a commit: its segments are read through the same cache.
    written
        .put_json(r#"{"id": "new", "t": "written after the reader opened"}"#)
        .unwrap();
    writer.commit().unwrap();
    assert!(c.get("new").unwrap().is_none(), "not before the refresh");
    // Looking for a document the reader does not see yet read no block: the cache holds what it held. The
    // comparison below counts on it under a refresh that keeps the first segment's entries, which would keep such a
    // block too, while a reader opened later never looks for `new` in the first segment.
    let unseen = stats(&reader);
    assert_eq!(
        (unseen.entries, unseen.bytes),
        (again.entries, again.bytes),
        "a lookup that found nothing"
    );
    reader.refresh().unwrap();
    let refreshed = stats(&reader);
    goes_on(&again, &refreshed);
    read_everything(&reader, &c);
    let after = stats(&reader);
    goes_on(&refreshed, &after);
    assert!(
        after.hits + after.misses > refreshed.hits + refreshed.misses,
        "{refreshed:?} -> {after:?}"
    );
    // The new segment's blocks are in this cache, beside the first segment's.
    assert!(
        after.entries > again.entries && after.bytes > again.bytes,
        "{again:?} -> {after:?}"
    );

    // Every block those reads need is in the cache now, whatever the refresh kept: the same reads again only hit,
    // and add nothing.
    read_everything(&reader, &c);
    let reread = stats(&reader);
    assert_eq!(reread.misses, after.misses, "{after:?} -> {reread:?}");
    assert!(reread.hits > after.hits, "{after:?} -> {reread:?}");
    assert_eq!(
        (reread.entries, reread.bytes),
        (after.entries, after.bytes),
        "{after:?} -> {reread:?}"
    );

    // And each block is there once, none left of what the refresh replaced. Measured, not estimated: a reader
    // opened now, on the same commit, with a cache of its own of the same size, makes the same reads, and holds
    // exactly the blocks of both segments that its open and those reads need. The refreshed reader holds as many
    // entries and bytes: a block held twice, or one left of a segment that was replaced, would be an entry and
    // bytes more, and the new segment's blocks missing would be fewer. That is so however large the new segment is
    // beside the first.
    let (filled, hits) = opened_now(&path, after.capacity);
    assert_eq!(
        (after.entries, after.bytes),
        (filled.entries, filled.bytes),
        "refreshed: {after:?}, opened on the same commit: {filled:?}"
    );
    // With both caches full, the same reads are the same hits in each.
    assert_eq!(reread.hits - after.hits, hits, "{after:?} -> {reread:?}");
    reader.close().unwrap();
    writer.close().unwrap();
}

/// The reads [`a_refresh_keeps_the_cache_and_its_counters`] makes once its reader sees the second commit: the new
/// document, then the first segment's ([`read_all`]).
fn read_everything(db: &Db, c: &Collection) {
    assert!(c.get("new").unwrap().is_some());
    read_all(db, c);
}

/// A read-only `Db` opened now at `path`, with a cache of its own of `capacity`, which evicts nothing here: what
/// its cache holds after [`read_everything`], and how many hits the same reads are once it holds them.
fn opened_now(path: &Path, capacity: u64) -> (BlockCacheStats, u64) {
    let db = OpenOptions::new()
        .read_only(true)
        .block_cache_bytes(capacity)
        .open(path)
        .unwrap();
    let c = db.collection("c").unwrap();
    read_everything(&db, &c);
    let filled = stats(&db);
    read_everything(&db, &c);
    let again = stats(&db);
    assert_eq!(again.misses, filled.misses, "{filled:?} -> {again:?}");
    assert_eq!(
        (again.entries, again.bytes),
        (filled.entries, filled.bytes),
        "{filled:?} -> {again:?}"
    );
    db.close().unwrap();
    (filled, again.hits - filled.hits)
}

/// Invariant 5: the counters and the cache are the open's own, and nothing of them is in the file.
#[test]
fn a_reopened_db_starts_from_an_empty_cache() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");
    committed(&path);
    let open = || {
        OpenOptions::new()
            .read_only(true)
            .block_cache_bytes(1 << 20)
            .open(&path)
            .unwrap()
    };
    let first = open();
    let opened = stats(&first);
    assert_eq!(opened.hits, 0, "an open finds nothing in a new cache");
    let c = first.collection("c").unwrap();
    read_all(&first, &c);
    read_all(&first, &c);
    let used = stats(&first);
    assert!(used.hits > 0 && used.misses > opened.misses, "{used:?}");
    first.close().unwrap();

    // The same file, the same options: the same counters as the first open had, not the ones it ended with.
    let second = open();
    assert_eq!(stats(&second), opened);
    let c = second.collection("c").unwrap();
    read_all(&second, &c);
    read_all(&second, &c);
    assert_eq!(stats(&second), used, "the same reads, counted from zero");
    second.close().unwrap();
}
