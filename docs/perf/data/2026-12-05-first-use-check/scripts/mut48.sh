#!/bin/sh
# 15.2.48 mutation check: restore from a copy, never git checkout. The end-to-end test runs from its built binary under
# `timeout`, so a hang ends.
set -u
cd /home/tomasito/dev/persia
O=/tmp/persia-wave8/w10/mut48
F=crates/persia-engine/src/segment/read/fst_check.rs
cp $F $O/fst_check.rs.keep
mutant() { # name, sed expression
  cp $O/fst_check.rs.keep $F
  sed -i "$2" $F
  if cmp -s $F $O/fst_check.rs.keep; then echo "$1 NOT APPLIED" >> $O/results.txt; return; fi
  /tmp/persia-wave8/cg cargo test -p persia-engine --features test-hooks --lib fst_check > $O/$1-lib.log 2>&1; echo "$1 lib exit $?" >> $O/results.txt
  /tmp/persia-wave8/cg cargo test -p persia-engine --features test-hooks --test segment --no-run > $O/$1-build.log 2>&1 || { echo "$1 BUILD FAILED" >> $O/results.txt; return; }
  bin=$(grep -o 'target/debug/deps/segment-[0-9a-f]*' $O/$1-build.log | head -1)
  timeout 300 $bin --exact fst_damage::a_dictionary_with_paths_that_end_in_no_key_is_corrupt_at_its_first_use > $O/$1-e2e.log 2>&1; echo "$1 e2e exit $? (124 = timed out at 300 s)" >> $O/results.txt
}
mutant m1-no-rule 's/if s.keys == 0 /if s.keys == u64::MAX /'
mutant m2-root-too 's/sums.len().saturating_add(1) < self.count/sums.len() < self.count/'
cp $O/fst_check.rs.keep $F
cmp $F $O/fst_check.rs.keep && echo restored >> $O/results.txt
