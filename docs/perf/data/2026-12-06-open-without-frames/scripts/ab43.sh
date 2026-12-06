#!/bin/sh
# 15.2.43: A/B of the rows after43 read slower, on the binaries of bench43.sh: base, head, base, head, each its own
# baseline (ab-base-1, ab-head-1, ...), after a quiet wait. Usage: ab43.sh <label>
set -u
T=/tmp/persia-wave8/t43; B=$T/bin; O=$T/bench; L=${1:?label}
export CRITERION_HOME=$T/crit-$L; [ -e $CRITERION_HOME ] && { echo "STOP: exists"; exit 1; }
i=0; while :; do l=$(cut -d' ' -f1 /proc/loadavg); busy=$(pgrep -x 'cargo|rustc|rust-analyzer|clippy-driver' | wc -l); [ "$busy" = 0 ] && awk "BEGIN{exit !($l < 1.5)}" && break; i=$((i+1)); [ $i -gt 360 ] && { echo "STOP: not quiet"; exit 1; }; sleep 5; done
for k in 1 2; do for side in base head; do
  $T/scripts/state.sh "before ab $L $side $k"
  $B/$side-read_only --bench 'read_only/(refresh_one_put|reopen)$' --save-baseline ab-$side-$k --noplot > $O/$L-read_only-$side-$k.log 2>&1
  $B/$side-search --bench 'search_suite/(term|or|sorted)' --save-baseline ab-$side-$k --noplot > $O/$L-search-$side-$k.log 2>&1
  $T/scripts/state.sh "after ab $L $side $k"
done; done
for f in $(find $CRITERION_HOME -name estimates.json -path '*ab-base-1*' | sort); do
  d=$(dirname $(dirname $f)); printf '%-36s' "${d#$CRITERION_HOME/}"
  for s in ab-base-1 ab-head-1 ab-base-2 ab-head-2; do jq -r '.median.point_estimate' $d/$s/estimates.json | awk '{printf " %10.3f", ($1>1e6)?$1/1e6:$1/1e3}'; done; echo
done | tee $O/$L-table.txt
echo "AB OK $L"
