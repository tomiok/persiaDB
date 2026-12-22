//! A read-write open whose scan from `log_end` ends in corruption (ROADMAP 2.4.10; SPEC §4.4, §4.5.1; ADR-0014).
//!
//! Invariants:
//! 1. Zeros and stale frames (`frame_seq` below the expected one) after the stop are truncated, with no quarantine.
//! 2. Other bytes are copied to a quarantine file, durably, before the container is truncated at the stop; the copy
//!    holds exactly the bytes from the stop to the old end.
//! 3. A valid frame at or above the expected `frame_seq` after the stop may be an acknowledged write: the open fails
//!    with `CorruptTail { acknowledged: Some(its offset) }` and changes nothing, unless `Repair::Quarantine`.
//! 4. Without a path (`open_on`) nothing can be quarantined: anything but zeros and stale frames fails the open.
//! 5. A crash at any step of a quarantining open never loses the tail: either the container is unchanged, or it is
//!    truncated and a quarantine file holding the whole tail is durable.
//! 6. A `Segment` or `TombstoneSidecar` frame after the stop at or above the expected `frame_seq` is a cut commit's
//!    step 1 frame and not itself acknowledged (ROADMAP 15.2.27): it does not refuse the open, but it is garbage as in
//!    2 (its payload may hold the only copy of a damaged WAL frame's records), so the tail is quarantined, then
//!    truncated, and without a path the open fails as in 4. A WAL or `Manifest` frame behind it at or above the
//!    expected `frame_seq` still makes the open refuse as in 3: a `Manifest` frame is appended only after its
//!    commit's step 1 synced, so whatever is damaged in front of it was synced.
//! 7. The loss 6 accepts: a WAL frame at the stop damaged after its sync (zeroed, or one payload bit flipped), with
//!    only a cut commit's step 1 frames behind it, opens under `Repair::Safe`, and its records are then only in the
//!    quarantine file, which survives a crash. With the commit's `Manifest` frame behind as well, the open refuses.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::cast_possible_truncation
)]

use std::path::{Path, PathBuf};
use std::sync::Arc;

use persia_format::block::Compression;
use persia_format::frame::{FrameKind, ScanEnd, frame_len};
use persia_storage::container::sim::{CrashLoss, SimFault, SimFile};
use persia_storage::container::{Commit, Container, ContainerFile, Error, Mode, Repair};
use persia_storage::vfs::Vfs;
use persia_storage::vfs::sim::{SimFs, SimFsFile};

#[path = "support/chain.rs"]
mod chain;
use chain::chain;

const NONE: Compression = Compression::None;
const DB: &str = "/db/app.persia";

fn vfs(fs: &SimFs) -> Arc<dyn Vfs<File = SimFsFile>> {
    Arc::new(fs.clone())
}

/// A committed container with one or two synced WAL frames after `log_end`; returns the file system and the offsets
/// of the first frame and of the end of the first.
fn with_tail(two: bool) -> (SimFs, u64, u64) {
    let fs = SimFs::new();
    fs.create_dir(Path::new("/db")).unwrap();
    fs.sync_dir(Path::new("/")).unwrap();
    let mut c = Container::create_in(vfs(&fs), DB).unwrap();
    let m = c.append(FrameKind::Manifest, b"m", NONE).unwrap();
    c.commit(Commit {
        manifest: m,
        wal_start: m.end(),
        fence_token: 0,
    })
    .unwrap();
    let a = c.append(FrameKind::WalChunk, &[1; 1500], NONE).unwrap();
    if two {
        c.append(FrameKind::WalChunk, &[2; 100], NONE).unwrap();
    }
    c.sync().unwrap();
    (fs, a.offset, a.end())
}

/// Overwrites `bytes` at `offset` of the container, durably, outside the container's control.
fn damage(fs: &SimFs, offset: u64, bytes: &[u8]) {
    let f = fs.open(Path::new(DB), true).unwrap();
    f.write_all_at(bytes, offset).unwrap();
    f.sync_data().unwrap();
}

fn quarantine_files(fs: &SimFs) -> Vec<(PathBuf, Vec<u8>)> {
    fs.files()
        .into_iter()
        .filter(|(p, _)| p.to_string_lossy().contains(".quarantine."))
        .collect()
}

#[test]
fn an_append_torn_out_of_order_is_quarantined_then_truncated() {
    let (fs, a, _) = with_tail(false);
    // The first sector of frame `a` never reached the disk, later ones did: no magic, non-zero bytes after it.
    damage(&fs, a, &[0; 512]);
    let before = fs.read(Path::new(DB)).unwrap();
    let tail = before[a as usize..].to_vec();

    let ro = Container::open_in(vfs(&fs), DB, Mode::ReadOnly).unwrap();
    assert!(matches!(ro.recovery().scan_end, ScanEnd::Corrupt { offset, .. } if offset == a));
    drop(ro);
    assert_eq!(
        quarantine_files(&fs),
        [],
        "a read-only open quarantines nothing"
    );

    let c = Container::open_in(vfs(&fs), DB, Mode::ReadWrite).unwrap();
    assert_eq!(c.end(), a);
    assert_eq!(c.recovery().truncated_from, Some(before.len() as u64));
    let q = c.recovery().quarantined.clone().unwrap();
    assert!(
        q.to_string_lossy()
            .contains(&format!("app.persia.quarantine.{a:016x}.")),
        "{}",
        q.display()
    );
    drop(c);
    // Durable: what a crash right now keeps.
    let after = fs.crash(CrashLoss::All);
    assert_eq!(after.read(&q).unwrap(), tail);
    assert_eq!(after.read(Path::new(DB)).unwrap(), &before[..a as usize]);
    let c = Container::open_in(vfs(&after), DB, Mode::ReadWrite).unwrap();
    assert!(matches!(c.recovery().scan_end, ScanEnd::Clean { .. }));
}

#[test]
fn a_frame_that_may_be_acknowledged_is_kept_unless_repair_is_asked() {
    let (fs, a, b) = with_tail(true);
    // Frame `a` is damaged in the middle; frame `b`, synced after it, is whole and continues the run.
    damage(&fs, a + 600, &[0xEE; 8]);
    let before = fs.read(Path::new(DB)).unwrap();
    let err = Container::open_in(vfs(&fs), DB, Mode::ReadWrite).unwrap_err();
    assert!(
        matches!(err, Error::CorruptTail { offset, acknowledged: Some(at), .. } if offset == a && at == b),
        "{}",
        chain(&err)
    );
    assert!(
        err.to_string().contains("may hold acknowledged writes"),
        "{}",
        chain(&err)
    );
    assert_eq!(fs.read(Path::new(DB)).unwrap(), before, "nothing changed");
    assert_eq!(quarantine_files(&fs), []);

    let c = Container::open_in_with(vfs(&fs), DB, Mode::ReadWrite, Repair::Quarantine).unwrap();
    assert_eq!(c.end(), a);
    let q = c.recovery().quarantined.clone().unwrap();
    assert_eq!(fs.read(&q).unwrap(), &before[a as usize..]);
}

#[test]
fn zeros_and_stale_frames_are_truncated_without_quarantine() {
    let (fs, a, b) = with_tail(false);
    // Frame `a` lost its first sector; what follows is zeros and a stale copy of the committed Manifest frame.
    let committed = fs.read(Path::new(DB)).unwrap();
    let manifest = committed[12288..12288 + 40].to_vec(); // the Manifest frame, 1-byte payload
    let len = committed.len() as u64;
    damage(&fs, a, &vec![0; (len - a) as usize]);
    damage(&fs, b, &manifest);
    let c = Container::open_in(vfs(&fs), DB, Mode::ReadWrite).unwrap();
    assert_eq!(c.end(), a);
    assert_eq!(c.recovery().quarantined, None);
    assert_eq!(quarantine_files(&fs), []);
}

#[test]
fn without_a_path_nothing_is_quarantined() {
    let (fs, a, _) = with_tail(false);
    damage(&fs, a, &[0; 512]);
    let bytes = fs.read(Path::new(DB)).unwrap();
    let file = SimFile::from_bytes(bytes.clone());
    let err = Container::open_on(file.clone(), Mode::ReadWrite).unwrap_err();
    assert!(
        matches!(
            err,
            Error::CorruptTail {
                acknowledged: None,
                ..
            }
        ),
        "{}",
        chain(&err)
    );
    assert_eq!(file.bytes(), bytes);
}

#[test]
fn a_crash_while_quarantining_never_loses_the_tail() {
    let setup = || {
        let (fs, a, _) = with_tail(false);
        damage(&fs, a, &[0; 512]);
        (fs, a)
    };
    let (fs, _) = setup();
    let start = fs.mutations();
    Container::open_in(vfs(&fs), DB, Mode::ReadWrite).unwrap();
    let calls = fs.mutations() - start;
    for k in 0..=calls {
        for fault in [
            SimFault::FailAt(start + k),
            SimFault::ApplyThenFail(start + k),
        ] {
            let (fs, a) = setup();
            // Per run: every container gets its own random `db_uuid`.
            let before = fs.read(Path::new(DB)).unwrap();
            let tail = before[a as usize..].to_vec();
            fs.set_fault(Some(fault));
            let result = Container::open_in(vfs(&fs), DB, Mode::ReadWrite).map(drop);
            for loss in [
                CrashLoss::All,
                CrashLoss::Nothing,
                CrashLoss::Seeded(k),
                CrashLoss::Seeded(k + 99),
            ] {
                let ctx = format!("call {k}/{calls} {fault:?} {loss:?}: {result:?}");
                let crashed = fs.crash(loss);
                let container = crashed.read(Path::new(DB)).unwrap();
                let kept = quarantine_files(&crashed)
                    .into_iter()
                    .any(|(_, q)| q == tail);
                if container.len() as u64 == a {
                    assert!(kept, "{ctx}: truncated without a durable quarantine copy");
                } else {
                    assert!(
                        container == before,
                        "{ctx}: neither the old file nor truncated"
                    );
                }
                // Whatever happened, the next open succeeds.
                Container::open_in(vfs(&crashed), DB, Mode::ReadWrite)
                    .unwrap_or_else(|e| panic!("{ctx}: {}", chain(&e)));
            }
        }
    }
}

#[test]
fn a_failed_quarantine_copy_leaves_no_partial_file_and_the_container_unchanged() {
    let (fs, a, _) = with_tail(false);
    damage(&fs, a, &[0; 512]);
    let before = fs.read(Path::new(DB)).unwrap();
    // The open's calls: lock-free recovery reads nothing mutating until the quarantine file is created (call 0 from
    // here), then its first write (call 1) fails like a full disk would.
    let start = fs.mutations();
    fs.set_fault(Some(SimFault::FailAt(start + 1)));
    let err = Container::open_in(vfs(&fs), DB, Mode::ReadWrite).unwrap_err();
    assert!(matches!(err, Error::Io { .. }), "{}", chain(&err));
    fs.set_fault(None);
    let after = fs.crash(CrashLoss::Nothing);
    assert_eq!(after.read(Path::new(DB)).unwrap(), before);
    // The removal of the partial copy failed too (the process is "dead" after a fault), so a restart may still find
    // it; a later open must not be blocked by it and creates its own copy.
    let c = Container::open_in(vfs(&after), DB, Mode::ReadWrite).unwrap();
    assert_eq!(c.end(), a);
    let q = c.recovery().quarantined.clone().unwrap();
    assert_eq!(after.read(&q).unwrap(), &before[a as usize..]);
}

/// A committed container, then the frames of one commit's step 1 (SPEC §4.5) of `kinds`, in order, the first of
/// 1 500 bytes and the rest of 96, synced but not committed (the commit was cut before its slot); returns the file
/// system and each frame's offset.
fn with_cut_commit(kinds: &[FrameKind]) -> (SimFs, Vec<u64>) {
    let fs = SimFs::new();
    fs.create_dir(Path::new("/db")).unwrap();
    fs.sync_dir(Path::new("/")).unwrap();
    let mut c = Container::create_in(vfs(&fs), DB).unwrap();
    let m = c.append(FrameKind::Manifest, b"m", NONE).unwrap();
    c.commit(Commit {
        manifest: m,
        wal_start: m.end(),
        fence_token: 0,
    })
    .unwrap();
    let offsets = kinds
        .iter()
        .enumerate()
        .map(|(i, &kind)| {
            let payload = if i == 0 { vec![1; 1500] } else { vec![2; 96] };
            c.append(kind, &payload, NONE).unwrap().offset
        })
        .collect();
    c.sync().unwrap();
    (fs, offsets)
}

/// Invariant 6 (ROADMAP 15.2.27): a `Segment` or `TombstoneSidecar` frame after the stop belongs to a commit whose
/// superblock slot was never written, so it is not itself acknowledged whatever its `frame_seq`: the default
/// `Repair::Safe` open does not refuse, and copies the tail aside before truncating it, since the frame's payload may
/// hold the only copy of acknowledged records; without a path it still fails. The state is what a crash leaves when a
/// commit's step 1 appends two frames, its sync fails, and the write-back reorders them.
#[test]
fn a_cut_commits_frames_behind_a_torn_one_are_quarantined_then_truncated() {
    for kinds in [
        &[FrameKind::Segment, FrameKind::TombstoneSidecar][..],
        &[FrameKind::TombstoneSidecar, FrameKind::Segment],
        &[
            FrameKind::Segment,
            FrameKind::Segment,
            FrameKind::TombstoneSidecar,
        ],
    ] {
        // Two shapes: the first frame lost its first sector, or the whole frame never reached the disk (zeros at
        // the stop, which could as well be a damaged synced WAL frame the later frames' payload covers).
        for whole in [false, true] {
            let ctx = format!("{kinds:?}, whole first frame lost: {whole}");
            let (fs, offsets) = with_cut_commit(kinds);
            let a = offsets[0];
            let lost = if whole {
                (offsets[1] - a) as usize
            } else {
                512
            };
            damage(&fs, a, &vec![0; lost]);
            let before = fs.read(Path::new(DB)).unwrap();

            let ro = Container::open_in(vfs(&fs), DB, Mode::ReadOnly).unwrap();
            assert!(
                matches!(ro.recovery().scan_end, ScanEnd::Corrupt { offset, .. } if offset == a),
                "{ctx}"
            );
            assert!(!ro.recovery().stale_tail, "{ctx}: not a stale tail");
            drop(ro);

            let file = SimFile::from_bytes(before.clone());
            let err = Container::open_on(file.clone(), Mode::ReadWrite).unwrap_err();
            assert!(
                matches!(err, Error::CorruptTail { offset, acknowledged: None, .. } if offset == a),
                "{ctx}: without a path: {}",
                chain(&err)
            );
            assert_eq!(
                file.bytes(),
                before,
                "{ctx}: without a path nothing changed"
            );

            let c = Container::open_in(vfs(&fs), DB, Mode::ReadWrite)
                .unwrap_or_else(|e| panic!("{ctx}: the read-write open refused: {}", chain(&e)));
            assert_eq!(c.end(), a, "{ctx}");
            assert_eq!(
                c.recovery().truncated_from,
                Some(before.len() as u64),
                "{ctx}"
            );
            assert!(!c.recovery().stale_tail, "{ctx}");
            let q = c.recovery().quarantined.clone().unwrap();
            assert_eq!(fs.read(&q).unwrap(), &before[a as usize..], "{ctx}");
            assert_eq!(quarantine_files(&fs).len(), 1, "{ctx}");
            drop(c);
            let after = fs.crash(CrashLoss::All);
            assert_eq!(
                after.read(Path::new(DB)).unwrap(),
                &before[..a as usize],
                "{ctx}"
            );
            assert_eq!(
                after.read(&q).unwrap(),
                &before[a as usize..],
                "{ctx}: the quarantine copy survives the crash whole"
            );
            let c = Container::open_in(vfs(&after), DB, Mode::ReadWrite).unwrap();
            assert!(
                matches!(c.recovery().scan_end, ScanEnd::Clean { .. }),
                "{ctx}"
            );
        }
    }
}

/// Invariant 3 still: the search goes on past a cut commit's step 1 frame, and a WAL frame behind it at or above the
/// expected `frame_seq` may be a synced, acknowledged write (SPEC §4.5: a WAL frame is acknowledged by its sync
/// alone), so the open refuses unless `Repair::Quarantine`. The same for a `Manifest` frame, appended only after the
/// bytes in front of it were synced (so damage there was not a crash's), and for a `Padding` frame, which no writer
/// appends today and the rule does not vouch for.
#[test]
fn a_wal_manifest_or_padding_frame_behind_a_cut_commits_frame_is_still_kept() {
    for kinds in [
        &[FrameKind::Segment, FrameKind::WalChunk][..],
        &[
            FrameKind::Segment,
            FrameKind::TombstoneSidecar,
            FrameKind::WalChunk,
        ],
        &[FrameKind::Segment, FrameKind::Manifest],
        &[
            FrameKind::Segment,
            FrameKind::TombstoneSidecar,
            FrameKind::Manifest,
        ],
        &[FrameKind::Segment, FrameKind::Padding],
    ] {
        let ctx = format!("{kinds:?}");
        let (fs, offsets) = with_cut_commit(kinds);
        let a = offsets[0];
        let kept = *offsets.last().unwrap();
        damage(&fs, a, &[0; 512]);
        let before = fs.read(Path::new(DB)).unwrap();
        let err = Container::open_in(vfs(&fs), DB, Mode::ReadWrite).unwrap_err();
        assert!(
            matches!(err, Error::CorruptTail { offset, acknowledged: Some(at), .. } if offset == a && at == kept),
            "{ctx}: {}",
            chain(&err)
        );
        assert_eq!(
            fs.read(Path::new(DB)).unwrap(),
            before,
            "{ctx}: nothing changed"
        );
        assert_eq!(quarantine_files(&fs), [], "{ctx}");

        let c = Container::open_in_with(vfs(&fs), DB, Mode::ReadWrite, Repair::Quarantine).unwrap();
        assert_eq!(c.end(), a, "{ctx}");
        let q = c.recovery().quarantined.clone().unwrap();
        assert_eq!(fs.read(&q).unwrap(), &before[a as usize..], "{ctx}");
    }
}

/// A committed container, then an acknowledged (synced) WAL frame, then a flush's frames of `kinds`, synced, cut
/// before its slot; returns the file system and the WAL frame's offset and end.
fn with_wal_then_cut_commit(kinds: &[FrameKind]) -> (SimFs, u64, u64) {
    let fs = SimFs::new();
    fs.create_dir(Path::new("/db")).unwrap();
    fs.sync_dir(Path::new("/")).unwrap();
    let mut c = Container::create_in(vfs(&fs), DB).unwrap();
    let m = c.append(FrameKind::Manifest, b"m", NONE).unwrap();
    c.commit(Commit {
        manifest: m,
        wal_start: m.end(),
        fence_token: 0,
    })
    .unwrap();
    let wal = c.append(FrameKind::WalChunk, &[7; 1500], NONE).unwrap();
    c.sync().unwrap();
    for &kind in kinds {
        c.append(kind, &[7; 900], NONE).unwrap();
    }
    c.sync().unwrap();
    (fs, wal.offset, wal.end())
}

/// Invariant 7, the loss invariant 6 accepts (ROADMAP 15.2.27, ADR-0014 amendment item 2): a synced WAL frame at the
/// stop damaged after its sync (media damage, not a crash), with only a cut commit's step 1 frames behind it, opens
/// under the default `Repair::Safe`: the acknowledged records it held are then only in the quarantine file (and in
/// the cut segment's payload there), not in the opened container. The classifier cannot tell this from a crash that
/// tore the cut commit's own first frame: a damaged frame's header is checked only by the CRC in its trailer, and
/// what a segment holds is the engine's to read. Without a path the open still fails.
#[test]
fn a_damaged_synced_wal_frame_with_only_a_cut_commits_step_one_behind_is_kept_only_in_quarantine() {
    for kinds in [
        &[FrameKind::Segment][..],
        &[FrameKind::Segment, FrameKind::TombstoneSidecar],
    ] {
        // Two shapes of media damage: the frame zeroed, or one payload bit flipped under an intact header.
        for zeroed in [true, false] {
            let ctx = format!("{kinds:?}, zeroed: {zeroed}");
            let (fs, a, end) = with_wal_then_cut_commit(kinds);
            if zeroed {
                damage(&fs, a, &vec![0; (end - a) as usize]);
            } else {
                let at = a + 100;
                let byte = fs.read(Path::new(DB)).unwrap()[at as usize];
                damage(&fs, at, &[byte ^ 1]);
            }
            let before = fs.read(Path::new(DB)).unwrap();

            let file = SimFile::from_bytes(before.clone());
            let err = Container::open_on(file, Mode::ReadWrite).unwrap_err();
            assert!(
                matches!(err, Error::CorruptTail { offset, acknowledged: None, .. } if offset == a),
                "{ctx}: without a path: {}",
                chain(&err)
            );

            let c = Container::open_in(vfs(&fs), DB, Mode::ReadWrite)
                .unwrap_or_else(|e| panic!("{ctx}: {}", chain(&e)));
            assert_eq!(
                c.end(),
                a,
                "{ctx}: the damaged WAL frame is gone from the container"
            );
            let q = c.recovery().quarantined.clone().unwrap();
            drop(c);
            let after = fs.crash(CrashLoss::All);
            assert_eq!(after.read(&q).unwrap(), &before[a as usize..], "{ctx}");
            assert_eq!(
                after.read(Path::new(DB)).unwrap(),
                &before[..a as usize],
                "{ctx}"
            );
        }
    }
}

/// Invariant 7's limit: with the cut commit's `Manifest` frame behind the damaged WAL frame, step 1's sync had
/// succeeded, so the WAL frame was synced and its damage is not a crash's; the `Manifest` frame decides ADR-0014's
/// case 1 and the open refuses, naming it, and changes nothing.
#[test]
fn a_damaged_synced_wal_frame_with_a_cut_commits_manifest_behind_refuses() {
    for kinds in [
        &[FrameKind::Manifest][..],
        &[FrameKind::Segment, FrameKind::Manifest],
        &[
            FrameKind::Segment,
            FrameKind::TombstoneSidecar,
            FrameKind::Manifest,
        ],
    ] {
        let ctx = format!("{kinds:?}");
        let (fs, a, end) = with_wal_then_cut_commit(kinds);
        damage(&fs, a, &vec![0; (end - a) as usize]);
        let before = fs.read(Path::new(DB)).unwrap();
        let manifest = {
            let c = Container::open_in(vfs(&fs), DB, Mode::ReadOnly).unwrap();
            assert!(
                matches!(c.recovery().scan_end, ScanEnd::Corrupt { offset, .. } if offset == a),
                "{ctx}"
            );
            // The `Manifest` frame is the last one, with a 900-byte payload.
            before.len() as u64 - frame_len(900).unwrap()
        };
        let err = Container::open_in(vfs(&fs), DB, Mode::ReadWrite).unwrap_err();
        assert!(
            matches!(err, Error::CorruptTail { offset, acknowledged: Some(at), .. } if offset == a && at == manifest),
            "{ctx}: {}",
            chain(&err)
        );
        assert_eq!(
            fs.read(Path::new(DB)).unwrap(),
            before,
            "{ctx}: nothing changed"
        );
        assert_eq!(quarantine_files(&fs), [], "{ctx}");
    }
}
