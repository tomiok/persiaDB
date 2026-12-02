#!/bin/sh
# After mutate.sh: the test-hooks counters tests (skipped by `cargo test -p persia-engine`: the file is
# `#![cfg(feature = "test-hooks")]`), plain, then under mutation M1 (no pre-check), then restored.
set -u
R=/home/tomasito/dev/persia; T=/tmp/persia-wave8/t34; O=$T/out; CG=/tmp/persia-wave8/cg
until grep -q "mutate done" $T/mutate.out; do sleep 5; done
cd $R || exit 1
# a failing proptest writes a regressions file: untracked, new today, not ours to keep
git status --porcelain | grep '^?? .*proptest-regressions' | sed 's/^?? //' | while read -r f; do echo "removing $f"; rm -f "$f"; done
echo "mutate2 start $(date -Is); dirty: $(git status --porcelain crates | wc -l)"
$CG cargo test -p persia-engine --features test-hooks --test search_counters > $O/test-counters-c.log 2>&1
echo "counters plain: exit $?; $(grep -E '^test result' $O/test-counters-c.log | head -1)"
sed -i 's/threshold.is_some_and(|t| score < t)/{ let _ = (threshold, score); false }/' crates/persia-engine/src/search/top_k.rs
$CG cargo test -p persia-engine --features test-hooks --test search_counters > $O/mut-m1b-counters.log 2>&1
echo "m1 under test-hooks: exit $?; failed: $(grep -E '^test .* FAILED$' $O/mut-m1b-counters.log | sed 's/ \.\.\. FAILED//; s/^test //' | tr '\n' ' ')"
grep -A 3 "panicked" $O/mut-m1b-counters.log | head -6
git checkout -- crates/persia-engine
echo "mutate2 done $(date -Is); dirty: $(git status --porcelain crates | wc -l)"
