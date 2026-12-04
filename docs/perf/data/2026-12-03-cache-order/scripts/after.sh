#!/bin/sh
# 15.2.39 after: counters (base, head, base, head); criterion on the base binary --save-baseline t39-before, then the
# head binary --save-baseline t39-after (same filter, same CRITERION_HOME); then the rows, alternating base and head,
# plain and instrumented, run 1 and 2; then the frame-pointer records, base and head alternating, run 1 and 2.
set -u
T=/tmp/persia-wave8/t39; O=$T/out; B=$T/bin
P=/home/tomasito/dev/persia-wt/perf-batch1/benches/compare
IDX=$P/data/work/profile-persia-t33-after; Q=$P/data/msmarco/200k/queries-1.jsonl
FILTER='search_single_term_split/w3/(next|collect)$|search_fixed_cost/term/current/execute|search_top10/|search_relaxed/'
echo "after start $(date -Is)"
$T/machine-state.sh "after chain start"
for r in 1 2; do for s in base head; do
  $T/machine-state.sh "before counters $s r$r" > /dev/null
  PERSIA_PROFILE_INDEX=$IDX/bench.persia PERSIA_PROFILE_QUERIES=$Q $B/counters-$s --ignored --nocapture --exact counters_on_the_200k_index > $O/counters-$s-r$r.txt 2>&1
  echo "counters $s r$r exit $? $(date -Is)"
done; done
quiet() { n=0; while [ $n -lt 30 ]; do l=$(cut -d' ' -f1 /proc/loadavg); [ "$(echo "$l < 1.0" | bc)" = 1 ] && return; sleep 10; n=$((n+1)); done; echo "load did not settle: $(cat /proc/loadavg)"; }
mkdir -p $T/criterion
quiet; $T/machine-state.sh "before criterion base --save-baseline t39-before"
cd $T && CRITERION_HOME=$T/criterion $B/search-base --bench --save-baseline t39-before "$FILTER" > $O/criterion-before.log 2>&1; echo "criterion before exit $? $(date -Is)"
$T/machine-state.sh "after criterion before"
quiet; $T/machine-state.sh "before criterion head --save-baseline t39-after"
cd $T && CRITERION_HOME=$T/criterion $B/search-head --bench --save-baseline t39-after "$FILTER" > $O/criterion-after.log 2>&1; echo "criterion after exit $? $(date -Is)"
$T/machine-state.sh "after criterion after"
for r in 1 2; do
  $T/rows.sh after $r base=$B/adapter-persia-base head=$B/adapter-persia-head instr=$B/adapter-persia-instr instrhead=$B/adapter-persia-instr-head || exit 1
done
for r in 1 2; do for row in term and; do
  $T/perf-rows.sh after $r fp $B/adapter-persia-fp $row || exit 2
  $T/perf-rows.sh after $r fphead $B/adapter-persia-fp-head $row || exit 2
done; done
$T/machine-state.sh "after chain done"
echo "after done $(date -Is)"
