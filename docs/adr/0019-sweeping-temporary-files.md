# ADR-0019: Stale temporary files are swept under their lock, on request only

- Status: proposed
- Date: 2026-10-17
- Related: SPEC §4.5.1, §10.1.1; amends ADR-0012 (consequence "a crash can leave temporary files behind");
  ADR-0014, ADR-0016; ROADMAP 2.3.8, 2.3.11, 2.4.15, 2.4.19

## Context

A crashed `put` of the local store leaves an `@tmp.<nonce>.<n>` file next to the object it was writing (ADR-0012),
and a crashed create or compaction of a container leaves a `<name>.persia.tmp.*` or `<name>.persia.compact.*` file
next to it (the container's file name with the suffix appended; amended 2026-12-11, ROADMAP 10.1.85: this sentence
named them from the stem, but the code has always appended the suffix to the file name).
None of them holds acknowledged data, and readers skip them, but they take space for ever. ADR-0012 left open which
process may delete them and when. The container's sweep (ROADMAP 2.4.15) already answered this for its own files:
the writer that holds the container's lock removes the temporary files whose own lock is free.

The local store has no store-wide writer lock: any number of processes may `put` concurrently. Deleting another
process's temporary file never loses data (that `put` fails at its rename or link, and was never acknowledged), but
it does make a live write fail. Process ids cannot tell live writers from dead ones (ADR-0012: pid 1 in every
container, separate pid namespaces on one volume), and file ages depend on clocks and on how long a large write
takes.

## Decision

1. **The lock tells.** A `put` takes an exclusive lock on its temporary file (`flock` on Unix) right after creating
   it, and holds it until the temporary name is gone (renamed, or removed after `put_if_absent`'s link). A sweep
   opens each temporary file, takes its lock without waiting, and removes the file **while holding the lock**; a
   file whose lock is held is in use and kept. The lock dies with its process, so a crashed writer's file is
   immediately sweepable.
2. **The handshake closes the race.** Between creating its file and locking it, a `put` can lose it to a sweep. After
   taking the lock it checks that the name still names its file (`Vfs::same_file`); if the lock was held by a sweep,
   or the name is gone, it takes another name. Every `put` that reaches its rename therefore holds the lock on the
   file the name designates, and no sweep can remove it. A listing (`temporaries`, `Container::side_files`) also
   takes each lock for an instant; a `put` that meets a held lock removes its own just-created file before taking
   another name, so neither a listing nor a sweep leaves a file behind or makes a `put` fail.
3. **On request only.** Sweeping walks the whole store, so `LocalStorage::open` never does it.
   `LocalStorage::sweep_temporaries` and `temporaries` (list only) are called by an operator or a maintenance job,
   e.g. `persia store sweep` (ADR-0020). The container's `sweep_stale_files` stays as it is (2.4.15), and
   `Container::side_files` lists a container's temporary and quarantine files without opening it.
4. **Windows.** File locks there are mandatory (`LockFileEx`), so neither `put` nor a sweep takes them (ADR-0016):
   whether a temporary file is in use is unknown. A local store's sweep then removes nothing unless forced, which an
   operator does only while no other process writes to the store. The container's sweep needs no check on Windows:
   it holds the container's writer lock, which excludes the creates and compactions that make those files.
5. **Quarantine copies are never swept as stale.** They may hold acknowledged writes (ADR-0014). They are listed with
   the temporary files and removed only by `Container::remove_quarantine_files`, through a read-write handle, at an
   operator's explicit request, and only the copies named: `persia container sweep --quarantine` names those listed
   before its own open, never one that open's recovery just made.
6. **A lock is trusted only where it is per handle.** Where `flock` is emulated with per-process POSIX locks (Linux
   NFS, some FUSE and CIFS mounts), a lock belongs to the process, and closing any descriptor of the file releases it:
   a sweep in a writer's own process takes the lock the writer holds, and a listing there drops it. So a lock taken
   counts only on a local disk file system (`ContainerFile::locks_per_handle`, through ADR-0021's `is_local_disk`);
   elsewhere a temporary file's use is `Unknown`, as on Windows. A local store's sweep then removes it only when
   forced; a container's sweep never does (an operator removes those by hand, with the container closed).
7. **A lock taken on a file that stays is released explicitly** (ROADMAP 2.3.11). `flock` belongs to the open file
   description, and a child that another thread forks receives a copy of every descriptor until its `exec`, so a
   close alone may leave the lock held for a moment after the listing or sweep returns (SPEC §4.5.1, as for the
   writer lock). The next listing or sweep would then find a stale file in use and keep it. So a listing, and a sweep
   whose removal failed, unlock the file before closing it. A removed file is not unlocked: its name is gone, so no
   one can meet the lock. Where the use was `Unknown` (locks that may belong to the process) a lock taken is released
   too: if it is the process's, the close would release it anyway, a writer's of the same process included (decision
   6); if it belongs to the open file after all, the unlock is needed. A `put` or `put_if_absent` that fails leaving
   its temporary file (its removal failed too: after a failed rename or link, a failed identity check or write in
   `write_temp`, or a link that succeeded) unlocks it before closing it as well (ROADMAP 2.3.12). A write whose
   temporary name is gone (renamed over the object, or removed) does not unlock: the lock then follows the file to the
   object's name, or to no name, and nothing takes the lock of an object file (objects are used only through the
   store, SPEC §10.1.1), so a forked copy holding it until its `exec` delays no one; skipping it costs a successful
   write no system call, and no unlock can fail a durable `put`. An unlock failure is never swallowed: it is added to
   the write's error, which stays the `source` (with its kind and OS error code), as the failed removal is.

## Consequences

- A crash's leftovers are bounded by how often an operator sweeps; nothing grows without limit once sweeping is
  scheduled, and nothing is removed behind anyone's back.
- Each `put` makes three more system calls (a lock, then `fstat` and `stat` for the identity check by path); the lock is released when its handle
  is closed, once no descriptor a fork copied is left (decision 7).
- A sweep that takes a file in the instant before its writer locks it costs that writer one more temporary name,
  never an error.
- On Windows a local store's temporary files accumulate unless an operator forces a sweep while the store is idle.
- On network and FUSE file systems (decision 6) nothing is swept unless forced, and a container's leftovers there
  are removed by hand. A local disk file system missing from ADR-0021's list (FAT on Linux) is treated the same way:
  the cost of a wrong "not local" is a file left behind, of a wrong "local" a failed write.
- A listing in a writer's own process on such a file system still drops the writer's per-process lock when it closes
  its descriptor; with decision 6 no sweep acts on that, so it costs nothing.

## Alternatives considered

- **Age threshold** (remove `@tmp` files older than a grace period): portable, but it needs file times in the VFS and
  trusts clocks; a slow write of a large object can outlive any fixed threshold and fail.
- **Process ids in the name, checked for liveness**: wrong across pid namespaces and after pid reuse (ADR-0012).
- **Sweep at open**: frees space with no operator action, but every open, in every process, walks the whole tree.
- **A store-wide writer lock**: would make sweeping trivial, but the local store is shared by design (SPEC §10.1).
