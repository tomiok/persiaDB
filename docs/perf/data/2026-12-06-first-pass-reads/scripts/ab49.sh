#!/bin/sh
# 15.2.49: A/B of rows that read slower, on the binaries of bench49.sh: base, head, base, head, each its own baseline
# (ab-base-1, ab-head-1, ...), after a quiet wait. Derived from 15.2.43's ab43.sh.
# Usage: ab49.sh <label> <binary> <criterion filter>
set -u
T=/tmp/persia-wave8/t49; B=$T/bin; O=$T/bench; L=${1:?label}; BIN=${2:?binary}; F=${3:?filter}
export CRITERION_HOME=$T/crit-$L; mkdir -p $CRITERION_HOME
i=0; while :; do l=$(cut -d' ' -f1 /proc/loadavg); busy=$(pgrep -x 'cargo|rustc|rust-analyzer|clippy-driver' | wc -l); [ "$busy" = 0 ] && awk "BEGIN{exit !($l < 1.5)}" && break; i=$((i+1)); [ $i -gt 360 ] && { echo "STOP: not quiet"; exit 1; }; sleep 5; done
for k in 1 2; do for side in base head; do
  $T/scripts/state49.sh "before ab $L $BIN $side $k" || exit 1
  $B/$side-$BIN --bench "$F" --save-baseline ab-$side-$k --noplot > $O/$L-$BIN-$side-$k.log 2>&1
  $T/scripts/state49.sh "after ab $L $BIN $side $k" || exit 1
done; done
for f in $(find $CRITERION_HOME -name estimates.json -path '*ab-base-1*' | sort); do
  d=$(dirname $(dirname $f)); printf '%-44s' "${d#$CRITERION_HOME/}"
  for s in ab-base-1 ab-head-1 ab-base-2 ab-head-2; do jq -r '.median.point_estimate' $d/$s/estimates.json | awk '{printf " %10.3f", ($1>1e6)?$1/1e6:$1/1e3}'; done; echo
done | tee $O/$L-$BIN-table.txt
echo "AB OK $L"
