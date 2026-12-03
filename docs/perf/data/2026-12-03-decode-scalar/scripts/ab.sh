#!/bin/sh
# Alternating A/B of the base (105750a, built in its own worktree and target dir) and head (c7270de) bench binaries on
# every row the after run flagged or the leaf names: base, head, base, head. Each binary has its own CRITERION_HOME;
# the comparison is the absolute times of the same round. Nothing else runs; no cargo.
set -u
T=/tmp/persia-wave8/t35; O=$T/out/ab; mkdir -p $O
F='search_single_term_split/|search_fixed_cost/term/current/execute|search_top10/term|search_top10/and$|search_relaxed/l3$|search_relaxed/l3/tiers|search_relaxed/l5/|search_relaxed/filters/never|search_relaxed/facets/fill/plain'
cd $T || exit 1
for i in 1 2; do
  for b in base c7270de; do
    n=0; while [ $n -lt 30 ]; do l=$(cut -d' ' -f1 /proc/loadavg); if [ "$(echo "$l < 1.5" | bc)" = 1 ]; then break; fi; sleep 10; n=$((n+1)); done
    $T/machine-state.sh "before A/B $b round $i"
    CRITERION_HOME=$O/criterion-$b $T/bin/search-$b --bench "$F" > $O/$b-r$i.log 2>&1; echo "$b r$i exit $? $(date -Is)"
  done
done
$T/machine-state.sh "after A/B"
echo "ab done $(date -Is)"
