#!/bin/sh
# 15.2.34: one step's measurement: wait for the "before" chain, then (one cargo job at a time) the engine's tests and
# `search_single_term_split/w3/collect` against the saved `before` baseline. Usage: step.sh <name> [extra filter regex]
set -u
R=/home/tomasito/dev/persia; T=/tmp/persia-wave8/t34; O=$T/out; CG=/tmp/persia-wave8/cg
name=$1; filter=${2:-search_single_term_split/w3/collect}
until grep -q "before done" $T/before.out; do sleep 5; done
cd $R || exit 1
echo "step $name start $(date -Is) $(git rev-parse --short HEAD) $(git status --porcelain | wc -l) changed files"
$CG cargo test -p persia-engine > $O/test-$name.log 2>&1; echo "test exit $? $(date -Is) $(grep -c 'test result: ok' $O/test-$name.log) ok suites, $(grep -c 'FAILED\|panicked' $O/test-$name.log) failures"
$T/machine-state.sh "before criterion step $name"
$CG cargo bench -p persia-engine --bench search -- --baseline before "$filter" > $O/criterion-$name.log 2>&1; echo "bench exit $? $(date -Is)"
$T/machine-state.sh "after criterion step $name"
grep -A 3 "^search_" $O/criterion-$name.log | grep -v "^--" 
echo "step $name done $(date -Is)"
