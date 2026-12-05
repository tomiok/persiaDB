#!/bin/sh
# 15.2.46 mutation and determinism check. Restores from copies, never git checkout.
set -u
cd /home/tomasito/dev/persia
O=/tmp/persia-wave8/w10/mut46
W=crates/persia-engine/src/search/word.rs
P=crates/persia-engine/tests/pruning.rs
cp $W $O/word.rs.keep; cp $P $O/pruning.rs.keep
run() { /tmp/persia-wave8/cg cargo test -p persia-engine --features test-hooks --test pruning -- "$@" ; }
# m1: a looser term block bound (src)
sed -i 's/score: scorer.bound_of_tfs(/score: 1.000_001 * scorer.bound_of_tfs(/' $W
grep -c "1.000_001 \* scorer" $W > $O/m1.applied
run term_block_bounds the_seed_of > $O/m1.log 2>&1; echo "m1 exit $?" >> $O/results.txt
cp $O/word.rs.keep $W
# m2: the guard raised past any corpus (test), twice: the same seed and minimal input both times
sed -i 's/prop_assert!(tight > 0 /prop_assert!(tight > 100_000 /' $P
grep -c "tight > 100_000" $P > $O/m2.applied
run term_block_bounds_are_tight > $O/m2a.log 2>&1; echo "m2a exit $?" >> $O/results.txt
run term_block_bounds_are_tight > $O/m2b.log 2>&1; echo "m2b exit $?" >> $O/results.txt
cp $O/pruning.rs.keep $P
cmp $W $O/word.rs.keep && cmp $P $O/pruning.rs.keep && echo restored >> $O/results.txt
