#!/bin/sh
# t42 (15.2.42): the five heaviest `facet` queries alone (docs/perf/2026-12-04-column-decode.md §4: f096 "from",
# f068 "your", f067 "which", f151 "more", f063 "other") on the base-shape 200k index: rec42.sh <phase> <plain> <fp>.
# (1) each query alone, the plain adapter, 20 passes after 1 warm-up, twice (p50/p99, context);
# (2) perf record cycles:u -F 4000 --call-graph fp of the fp adapter, 1500 passes after 1 warm-up, each query twice
#     (r1 over the five, then r2), folded by perf script into <name>.stacks (period + frames) for split42.awk.
# Every step's exit status checked; the profiling state read back before and after each run; records never overwritten.
set -u
T=/tmp/persia-wave8/t42; O=$T/out; PH=$1; PLAIN=$2; FP=$3
P=/home/tomasito/dev/persia-wt/perf-batch1/benches/compare
IDX=$P/data/work/profile-persia-t33-after
QS="f096 f068 f067 f151 f063"
chk() { [ "$(du -sb $IDX | cut -f1)" = 84250720 ] || { echo "STOP: index shape changed: $(du -sb $IDX)"; exit 1; }; }
for b in $PLAIN $FP; do [ -x $b ] || { echo "STOP: no $b"; exit 2; }; done
echo "rec42 $PH start $(date -Is) plain $(sha256sum $PLAIN | cut -c1-16) fp $(sha256sum $FP | cut -c1-16)"; $T/machine-state.sh "rec42 $PH start" > /dev/null
for r in 1 2; do for q in $QS; do chk
  n=$PH-$q-alone-r$r; [ -e $O/perq/$n.json ] && { echo "STOP: $O/perq/$n.json exists"; exit 4; }
  $T/machine-state.sh "before alone $n" > /dev/null
  $PLAIN profile --dir $IDX --queries $O/perq/q/$q --kinds facet --passes 20 --warmup-passes 1 > $O/perq/$n.json 2> $O/perq/$n.err; s=$?
  $T/machine-state.sh "after alone $n exit $s" > /dev/null; [ $s = 0 ] || { echo "STOP: alone $n exit $s"; exit 3; }
  echo "alone $n $(jq -c '.rows.facet.latency | [.p50_ms, .p99_ms, .mean_ms]' $O/perq/$n.json)"
done; done
for r in 1 2; do for q in $QS; do chk
  n=$PH-$q-fp-r$r; d=$O/perf/$n.data; [ -e $d ] && { echo "STOP: $d exists"; exit 4; }
  $T/machine-state.sh "before perf $n" > /dev/null
  perf record -q -e cycles:u -F 4000 --call-graph fp -o $d -- $FP profile --dir $IDX --queries $O/perq/q/$q --kinds facet --passes 1500 --warmup-passes 1 > $O/perf/$n.json 2> $O/perf/$n.err; s=$?
  $T/machine-state.sh "after perf $n exit $s" > /dev/null; echo "perf $n exit $s $(date -Is)"; [ $s = 0 ] || exit 3
  [ -e $d.old ] && { echo "STOP: $d.old exists (a record overwritten)"; exit 4; }
done; done
$T/machine-state.sh "rec42 $PH records done" > /dev/null; echo "rec42 $PH records done $(date -Is)"
