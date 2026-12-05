#!/bin/sh
# t42: adapters given as tag=binary, alternating forward then reverse: the `facet` and `sorted` rows' warm profiles
# (20 passes after 1 warm-up) and the five heaviest `facet` queries alone (p50, 20 passes). ab42b.sh <outdir> tag=bin...
set -u
T=/tmp/persia-wave8/t42; O=$1; shift
P=/home/tomasito/dev/persia-wt/perf-batch1/benches/compare
IDX=$P/data/work/profile-persia-t33-after; Q=$P/data/msmarco/200k/queries-1.jsonl
mkdir -p $O; C="$*"; R=$(echo $C | tr ' ' '\n' | tac | tr '\n' ' ')
[ "$(du -sb $IDX | cut -f1)" = 84250720 ] || { echo "STOP: index shape"; exit 1; }
for c in $C; do b=${c#*=}; [ -x $b ] || { echo "STOP: no $b"; exit 2; }; echo "bin ${c%%=*} $(sha256sum $b | cut -c1-16)"; done
$T/machine-state.sh "ab42b $O start" > /dev/null
for run in 1 2; do case $run in 1) list=$C;; 2) list=$R;; esac
  for c in $list; do l=${c%%=*}; bin=${c#*=}
    for row in facet sorted; do
      [ -e $O/$row-$l-r$run.json ] && { echo "STOP: exists"; exit 4; }
      $bin profile --dir $IDX --queries $Q --kinds $row --passes 20 --warmup-passes 1 > $O/$row-$l-r$run.json 2>/dev/null || { echo "STOP $l $row"; exit 3; }
    done
    h=""; for n in f096 f068 f067 f151 f063; do
      v=$($bin profile --dir $IDX --queries $T/out/perq/q/$n --kinds facet --passes 20 --warmup-passes 1 2>/dev/null | jq '.rows.facet.latency.p50_ms') || { echo "STOP $l $n"; exit 3; }; h="$h $v"; done
    echo "$l r$run facet $(jq -c '.rows.facet.latency | [.p50_ms, .p99_ms, .mean_ms]' $O/facet-$l-r$run.json) sorted $(jq -c '.rows.sorted.latency | [.p50_ms, .p99_ms, .mean_ms]' $O/sorted-$l-r$run.json) heavy$h"
  done
done
$T/machine-state.sh "ab42b $O done" > /dev/null; echo done
