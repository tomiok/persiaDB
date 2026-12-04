#!/bin/sh
# 15.2.39 A/B on the rows the criterion pair showed slower: base (e18bd82, t39-base worktree, target-base), head
# (a7ed4c2, main checkout), alternating base, head, base, head, each run its own --save-baseline.
set -u
T=/tmp/persia-wave8/t39; O=$T/out/ab-align; B=$T/bin; mkdir -p $O $T/criterion-ab-align
F="${AB_FILTER:-search_relaxed/(l3/tiers|l1|l4/tiers|facets/fill)\$|search_top10/(and|and_proximity|or50)\$}"
quiet() { n=0; while [ $n -lt 30 ]; do l=$(cut -d' ' -f1 /proc/loadavg); [ "$(echo "$l < 1.0" | bc)" = 1 ] && return; sleep 10; n=$((n+1)); done; echo "load did not settle: $(cat /proc/loadavg)"; }
for r in 1 2; do for s in ${AB_SIDES:-base head}; do
  quiet; $T/machine-state.sh "before ab $s r$r" > /dev/null
  cd $T && CRITERION_HOME=$T/criterion-ab-align $B/search-$s-align --bench --save-baseline ab-$s-$r "$F" > $O/$s-r$r.log 2>&1
  echo "ab $s r$r exit $? $(date -Is)"; $T/machine-state.sh "after ab $s r$r" > /dev/null
done; done
