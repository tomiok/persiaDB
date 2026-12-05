# Mutation checks of ROADMAP 15.2.13 (ADR-0072)

Each mutant is a literal replacement (`replace.pl.txt <file> <mN.old> <mN.new>`) applied to a copy of the file, built and
tested, then the file restored from that copy and its SHA-256 checked. `results.txt` lists the failing tests of each.

| mutant | file | what it breaks |
|---|---|---|
| m1 | `segment/read.rs` `check_fst` | skips the lazy check entirely: the map is built with no structure or value check |
| m2 | `segment/read.rs` `check_fst` | checks the wrong section: a `TermDict`'s structure is checked on the `IdMap`'s bytes |
| m3 | `segment/read.rs` `fst` | marks the FST verified before its check passes: the unchecked map is cached, the check runs on the first call only |
| m4 | `db/read_only.rs` refresh | an incremental refresh takes a new segment in without checking its FSTs |
| m5 | `merge/merger.rs` `merge` | a merge reads its inputs without checking their FSTs |
| m6 | `db.rs` flush publish | a flush's segment is published without checking its FSTs |
| m7 | `db/merging.rs` merge publish | a merge's segment is published without checking its FSTs |
| m8 | `segment/read.rs` `reopen` | an evolution's reopen drops the checks the segment ran |

Every mutant compiled, and each failed at least one test.
