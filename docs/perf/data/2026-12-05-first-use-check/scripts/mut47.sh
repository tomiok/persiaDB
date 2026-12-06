#!/bin/sh
# 15.2.47 mutation check: restore from a copy, never git checkout.
set -u
cd /home/tomasito/dev/persia
O=/tmp/persia-wave8/w10/mut47
S=crates/persia-engine/src/merge/scheduler.rs
cp $S $O/scheduler.rs.keep
perl $O/m1.pl $O/scheduler.rs.keep > $S
if cmp -s $S $O/scheduler.rs.keep; then echo "m1 NOT APPLIED" >> $O/results.txt; else
  /tmp/persia-wave8/cg cargo test -p persia-engine --features test-hooks --test fst_checks_counted --test database_merge --no-fail-fast > $O/m1.log 2>&1; r=$?
  if grep -qE "^error\[E|^error: could not compile" $O/m1.log; then echo "m1 DID NOT COMPILE" >> $O/results.txt; else
    echo "m1-fresh-instance exit $r, failed: $(grep -c '^test .* FAILED$' $O/m1.log)" >> $O/results.txt; fi
fi
cp $O/scheduler.rs.keep $S
cmp $S $O/scheduler.rs.keep && echo restored >> $O/results.txt
