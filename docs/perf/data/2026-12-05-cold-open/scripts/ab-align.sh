#!/bin/sh
# t13 placement check: search_suite with every function 64-byte aligned (-C llvm-args=-align-all-functions=6), the
# base (548f132, its worktree and target dir) and the head (5785790) alternating base, head, head, base, each run after
# the 1-minute load falls below 1.0 (up to 5 minutes).
set -u
T=/tmp/persia-wave8/t12; O=$T/out/ab-align; S=$T/scripts; export CRITERION_HOME=$T/crit-ab-align
quiet() { k=0; while [ $k -lt 30 ]; do l=$(cut -d' ' -f1 /proc/loadavg); awk "BEGIN{exit !($l < 1.0)}" && return; sleep 10; k=$((k+1)); done; echo "load did not settle: $(cat /proc/loadavg)"; }
for x in base:1 head:1 head:2 base:2; do side=${x%%:*}; run=${x#*:}
  quiet; $S/machine-state.sh "before ab-align $side r$run"
  $T/bin/search-$side-align --bench search_suite --warm-up-time 1 --measurement-time 3 --save-baseline al-$side-r$run > $O/$side-r$run.log 2>&1 || { echo "STOP $side $run"; exit 1; }
  $S/machine-state.sh "after ab-align $side r$run"
done
echo "AB-ALIGN OK"
