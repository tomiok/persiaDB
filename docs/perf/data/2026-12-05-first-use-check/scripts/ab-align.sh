#!/bin/sh
# 15.2.44 batch placement check, as #165's ab-align.sh: search_suite and open_13_segments with every function 64-byte
# aligned (-C llvm-args=-align-all-functions=6), the base (8ae11ee, worktree w10-base, its own target dir) and the head
# (677ceed6, its own target dir) alternating base, head, head, base, each after the 1-minute load falls below 1.0.
set -u
W=/tmp/persia-wave8/w10; O=$W/bench; export CRITERION_HOME=$W/crit-ab-align
quiet() { k=0; while [ $k -lt 30 ]; do l=$(cut -d' ' -f1 /proc/loadavg); awk "BEGIN{exit !($l < 1.0)}" && return; sleep 10; k=$((k+1)); done; echo "load did not settle: $(cat /proc/loadavg)"; }
for x in base:1 head:1 head:2 base:2; do side=${x%%:*}; run=${x#*:}
  quiet; $W/state.sh "before ab-align $side r$run"
  $W/bin/search-$side-align --bench search_suite --warm-up-time 1 --measurement-time 3 --save-baseline al-$side-r$run --noplot > $O/ab-align-search-$side-r$run.log 2>&1 || { echo "STOP search $side $run"; exit 1; }
  $W/bin/database-$side-align --bench open_13_segments --save-baseline al-$side-r$run --noplot > $O/ab-align-open-$side-r$run.log 2>&1 || { echo "STOP open $side $run"; exit 1; }
  $W/state.sh "after ab-align $side r$run"
done
echo "AB-ALIGN OK"
