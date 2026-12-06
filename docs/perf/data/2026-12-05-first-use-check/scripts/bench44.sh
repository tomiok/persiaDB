#!/bin/sh
# 15.2.44 batch: criterion before/after. The base binaries (bin/base-*, built at a8981e15 = origin/main 8ae11ee's code
# plus a test, in the main checkout's target directory) save `before`; the head's (bin/head-*, the same target
# directory, at the batch head) save `after`, bench by bench: base then head for each binary. Medians come from
# estimates.json. Waits for a quiet machine first. Usage: bench44.sh <label>
set -u
W=/tmp/persia-wave8/w10; B=$W/bin; O=$W/bench; L=${1:?label}
mkdir -p $O; export CRITERION_HOME=$W/crit-$L
[ -e $CRITERION_HOME ] && { echo "STOP: $CRITERION_HOME exists"; exit 1; }
i=0; while :; do l=$(cut -d' ' -f1 /proc/loadavg); busy=$(pgrep -x 'cargo|rustc|rust-analyzer|clippy-driver' | wc -l); [ "$busy" = 0 ] && awk "BEGIN{exit !($l < 1.5)}" && break; i=$((i+1)); [ $i -gt 360 ] && { echo "STOP: not quiet"; exit 1; }; sleep 5; done
run() { # binary filter
  for side in base head; do
    base=before; [ $side = head ] && base=after
    $W/state.sh "before bench $L $1 $side"
    $B/$side-$1 --bench "$2" --save-baseline $base --noplot > $O/$L-$1-$side.log 2>&1 || { echo "STOP: $1 $side"; exit 1; }
    $W/state.sh "after bench $L $1 $side"
  done
}
run segment 'segment_open|segment_merge'
run database 'open_13_segments'
run read_only 'reopen_13_segments'
run search 'search_suite'
echo "BENCH OK $L"
