#!/bin/sh
# 15.2.44 mutation check (the four the leaf names, some in two places). Each mutant: one sed on a copy-restored file,
# a check that it changed the file, then the FST unit tests and the corruption suites. Restores from copies, never git.
set -u
cd /home/tomasito/dev/persia
O=/tmp/persia-wave8/w10/mut44; mkdir -p $O
FC=crates/persia-engine/src/segment/read/fst_check.rs
RD=crates/persia-engine/src/segment/read.rs
cp $FC $O/fst_check.rs.keep; cp $RD $O/read.rs.keep
restore() { cp $O/fst_check.rs.keep $FC; cp $O/read.rs.keep $RD; }
mutant() { # name file sed-expression
  restore
  sed -i "$3" $2
  keep=$O/$(basename $2).keep
  if cmp -s $2 $keep; then echo "$1 NOT APPLIED" >> $O/results.txt; return; fi
  /tmp/persia-wave8/cg cargo test -p persia-engine --features test-hooks --lib fst_check > $O/$1-lib.log 2>&1; lib=$?
  if grep -qE "^error\[E|^error: could not compile" $O/$1-lib.log; then echo "$1 DID NOT COMPILE" >> $O/results.txt; return; fi
  /tmp/persia-wave8/cg cargo test -p persia-engine --features test-hooks --test segment --test database_fst_damage --test database_replay --test fst_checks_counted --no-fail-fast > $O/$1-int.log 2>&1; int=$?
  echo "$1 lib exit $lib, integration exit $int, failed: $(grep -h '^test .* FAILED$' $O/$1-lib.log $O/$1-int.log | wc -l)" >> $O/results.txt
}
# 1. skip the structure half: transitions out of byte order, and a transition to a non-node byte, both accepted
mutant m1a-no-input-order $FC 's/            node.check_inputs(addr)?;/            let _ = node.check_inputs(addr);/'
mutant m1b-no-target-check $FC 's/                    .ok_or(FstDamage {/                    .or(Some(R::EMPTY_FINAL)).ok_or(FstDamage {/'
# 2. skip the value half: a TermDict's values never checked; an IdMap's walk skipped
mutant m2a-ranks-always $FC 's/        ranks: matches!(total.run, Run::Empty | Run::From(0)),/        ranks: true,/'
mutant m2b-no-id-walk $RD 's#            check_id_values(.map, doc_count, shape.keys).map_err(fst_error)?;#            // mutant m2b: no IdMap walk#'
# 3. off-by-one in the key count: a run's next value, and the empty final node's keys
mutant m3a-run-off-by-one $FC 's/            Self::From(first) if first.checked_add(keys) == Some(start) => self,/            Self::From(first) if first.checked_add(keys.saturating_sub(1)) == Some(start) => self,/'
mutant m3b-empty-final-keys $FC '/^impl Record for Narrow/,/^}/s/        keys: 1,/        keys: 2,/'
# 4. accept a duplicate IdMap docid: in the plain bitmap, and in the RoaringBitmap
mutant m4a-plain-dup $RD 's/                let new = \*word . bit == 0;/                let new = true;/'
mutant m4b-roaring-dup $RD 's/            Self::Roaring(set) => set.insert(docid),/            Self::Roaring(set) => { set.insert(docid); true }/'
restore
cmp $FC $O/fst_check.rs.keep && cmp $RD $O/read.rs.keep && echo restored >> $O/results.txt
find crates/persia-engine -name '*.proptest-regressions' -newer $O/read.rs.keep -print >> $O/stray-regressions.txt
