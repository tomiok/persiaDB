#!/bin/sh
# Interleaved A/B of the base and head bench binaries on the rows the first after run moved, to tell a real change
# from the machine's thermal drift: base, head, base, head. Nothing else runs; no cargo.
set -u
T=/tmp/persia-wave8/t33; O=$T/out/${ABDIR:-ab}; mkdir -p $O
F='search_top10/|search_fixed_cost/term/current/execute|search_single_term_split/w3/|search_relaxed/plain|search_relaxed/l0$|search_relaxed/l2$|search_relaxed/facets/deep'
cd $T || exit 1
for i in 1 2; do
  for b in base ${HEAD:-head-split}; do
    n=0; while [ $n -lt 30 ]; do l=$(cut -d' ' -f1 /proc/loadavg); if [ "$(echo "$l < 1.5" | bc)" = 1 ]; then break; fi; sleep 10; n=$((n+1)); done
    $T/machine-state.sh "before A/B $b round $i"
    CRITERION_HOME=$O/criterion-$b $T/bin/search-$b --bench "$F" > $O/$b-r$i.log 2>&1; echo "$b r$i exit $? $(date -Is)"
  done
done
$T/machine-state.sh "after A/B"
