#!/bin/sh
# t40 row measurements on the base-shape 200k index: m40.sh <phase> <plain adapter> <fp adapter> <counting adapter or ->
# (1) counts: the counting adapter over 1 and 3 passes of `sorted` and `facet` from a cold open, r1 and r2 (per warm
#     query = (3 passes - 1 pass) / 400);
# (2) the warm profile (20 passes after 1 warm-up) of the plain adapter, r1 and r2 (latency and cache counters, context);
# (3) perf record (cycles:u, -F 4000, 100 passes after 1 warm-up): self time (plain) and frame-pointer call graphs (fp),
#     each row twice, alternating; self report (--sort sym), classify14.awk, the fp record folded by incl40.sh.
# Every step's exit status checked; the profiling state read back before and after each run.
set -u
T=/tmp/persia-wave8/t40; O=$T/out; PH=$1; PLAIN=$2; FP=$3; CNT=$4
P=/home/tomasito/dev/persia-wt/perf-batch1/benches/compare
IDX=$P/data/work/profile-persia-t33-after; Q=$P/data/msmarco/200k/queries-1.jsonl
chk() { [ "$(du -sb $IDX | cut -f1)" = 84250720 ] || { echo "STOP: index shape changed: $(du -sb $IDX)"; exit 1; }; }
for b in $PLAIN $FP; do [ -x $b ] || { echo "STOP: no $b"; exit 2; }; done
echo "m40 $PH start $(date -Is) plain $(sha256sum $PLAIN | cut -c1-16) fp $(sha256sum $FP | cut -c1-16)"; $T/machine-state.sh "m40 $PH start" > /dev/null
if [ "$CNT" != - ]; then
  [ -x $CNT ] || { echo "STOP: no $CNT"; exit 2; }
  echo "counting adapter $(sha256sum $CNT | cut -c1-16)"
  for r in 1 2; do for row in sorted facet; do for np in 1 3; do chk
    n=$PH-$row-p$np-r$r; [ -e $O/count/$n.log ] && { echo "STOP: $O/count/$n.log exists"; exit 4; }
    $T/machine-state.sh "before count $n" > /dev/null
    PERSIA_T40_LOG=$O/count/$n.log $CNT profile --dir $IDX --queries $Q --kinds $row --passes $np --warmup-passes 0 > $O/count/$n.json 2> $O/count/$n.err; s=$?
    $T/machine-state.sh "after count $n exit $s" > /dev/null; echo "count $n exit $s $(date -Is)"; [ $s = 0 ] || exit 3
    grep -q '^end$' $O/count/$n.log || { echo "STOP: $n wrote no counters"; exit 3; }
  done; done; done
fi
for r in 1 2; do for row in sorted facet; do chk
  n=$PH-$row-warm-r$r; [ -e $O/prof/$n.json ] && { echo "STOP: $O/prof/$n.json exists"; exit 4; }
  $T/machine-state.sh "before profile $n" > /dev/null
  $PLAIN profile --dir $IDX --queries $Q --kinds $row --passes 20 --warmup-passes 1 > $O/prof/$n.json 2> $O/prof/$n.err; s=$?
  $T/machine-state.sh "after profile $n exit $s" > /dev/null; echo "profile $n exit $s $(date -Is)"; [ $s = 0 ] || exit 3
done; done
for r in 1 2; do for row in sorted facet; do for kind in self fp; do chk
  n=$PH-$row-$kind-r$r; d=$O/perf/$n.data; [ -e $d ] && { echo "STOP: $d exists"; exit 4; }
  case $kind in self) bin=$PLAIN; cg="";; fp) bin=$FP; cg="--call-graph fp";; esac
  $T/machine-state.sh "before perf $n" > /dev/null
  perf record -q -e cycles:u -F 4000 $cg -o $d -- $bin profile --dir $IDX --queries $Q --kinds $row --passes 100 --warmup-passes 1 > $O/perf/$n.json 2> $O/perf/$n.err; s=$?
  $T/machine-state.sh "after perf $n exit $s" > /dev/null; echo "perf $n exit $s $(date -Is)"; [ $s = 0 ] || exit 3
  [ -e $O/perf/$n.data.old ] && { echo "STOP: $n.data.old exists (a record overwritten)"; exit 4; }
  perf report -i $d --no-children --sort sym -g none --stdio --percent-limit 0.2 2>/dev/null | grep -v '^$' > $O/perf/$n.self.txt
  awk -f $T/scripts/classify14.awk $O/perf/$n.self.txt > $O/perf/$n.classified.txt
  if [ $kind = fp ]; then perf script -i $d -F period,ip,sym 2>/dev/null | $T/incl40.sh /dev/stdin > $O/perf/$n.incl.txt; fi
done; done; done
$T/machine-state.sh "m40 $PH done" > /dev/null; echo "m40 $PH done $(date -Is)"
