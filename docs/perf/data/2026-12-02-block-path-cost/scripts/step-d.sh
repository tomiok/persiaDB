#!/bin/sh
# 15.2.34 step d: format + engine tests (the counters with test-hooks), then the bitpack unpack bench and w3/collect
# against their saved `before` baselines. One cargo job at a time.
set -u
R=/home/tomasito/dev/persia; T=/tmp/persia-wave8/t34; O=$T/out; CG=/tmp/persia-wave8/cg
cd $R || exit 1
echo "step d start $(date -Is) $(git rev-parse --short HEAD) $(git status --porcelain crates | wc -l) changed files"
$CG cargo test -p persia-format > $O/test-d-format.log 2>&1; echo "format test exit $? $(date -Is) $(grep -c 'test result: ok' $O/test-d-format.log) ok suites"
$CG cargo test -p persia-engine > $O/test-d.log 2>&1; echo "engine test exit $? $(date -Is) $(grep -c 'test result: ok' $O/test-d.log) ok suites, $(grep -c 'FAILED$' $O/test-d.log) failures"
$CG cargo test -p persia-engine --features test-hooks --test search_counters > $O/test-d-counters.log 2>&1; echo "counters test exit $? $(date -Is)"
$T/machine-state.sh "before criterion step d"
$CG cargo bench -p persia-format --bench bitpack -- --baseline before unpack > $O/criterion-bitpack-d.log 2>&1; echo "bitpack bench exit $? $(date -Is)"
grep -A 2 "^bitpack/unpack" $O/criterion-bitpack-d.log | grep "^bitpack\|change" 
$CG cargo bench -p persia-engine --bench search -- --baseline before 'search_single_term_split/w3/collect' > $O/criterion-d.log 2>&1; echo "bench exit $? $(date -Is)"
$T/machine-state.sh "after criterion step d"
grep -A 3 "^search_" $O/criterion-d.log | grep -v "^--"
echo "step d done $(date -Is)"
