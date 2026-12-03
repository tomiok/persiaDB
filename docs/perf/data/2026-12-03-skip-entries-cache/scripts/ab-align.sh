#!/bin/sh
# Context: the same A/B with every function 64-byte aligned (-C llvm-args=-align-all-functions=6) in both binaries; of the base (17931c0, built in its own worktree and target dir) and head (d96ded1) bench binaries on
# the flagged row (search_top10/or), the rest of search_top10 and the w3 walk: base, head, base, head. Each binary has its own CRITERION_HOME;
# the comparison is the absolute times of the same round. Nothing else runs; no cargo.
set -u
T=/tmp/persia-wave8/t38; O=$T/out/ab-align; mkdir -p $O
F='search_top10/|search_single_term_split/w3/|search_fixed_cost/term/current/execute'
cd $T || exit 1
for i in 1 2; do
  for b in base-align head-align; do
    n=0; while [ $n -lt 30 ]; do l=$(cut -d' ' -f1 /proc/loadavg); if [ "$(echo "$l < 1.5" | bc)" = 1 ]; then break; fi; sleep 10; n=$((n+1)); done
    $T/machine-state.sh "before A/B $b round $i"
    CRITERION_HOME=$O/criterion-$b $T/bin/search-$b --bench "$F" > $O/$b-r$i.log 2>&1; echo "$b r$i exit $? $(date -Is)"
  done
done
$T/machine-state.sh "after A/B"
echo "ab done $(date -Is)"
