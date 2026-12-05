#!/bin/sh
# t42 (context): the candidates of 15.2.42 apart, from one scratch build (knob42.patch: PERSIA_T42_WALK=0 counts from
# the bitmap after the walk as the base does, PERSIA_T42_BLOCK=0 reads every document's ords alone) against the base
# adapter: the `facet` row's warm profile (20 passes after 1 warm-up) and the five heaviest queries alone (p50, 20
# passes), each configuration twice (forward, then reverse). Exit status checked; state read before and after.
set -u
T=/tmp/persia-wave8/t42; O=$T/out/knob
P=/home/tomasito/dev/persia-wt/perf-batch1/benches/compare
IDX=$P/data/work/profile-persia-t33-after; Q=$P/data/msmarco/200k/queries-1.jsonl
C="base:base:1:1 off:knob:0:0 walk:knob:1:0 block:knob:0:1 both:knob:1:1"
R=$(echo $C | tr ' ' '\n' | tac | tr '\n' ' ')
[ "$(du -sb $IDX | cut -f1)" = 84250720 ] || { echo "STOP: index shape"; exit 1; }
$T/machine-state.sh "knob42 start" > /dev/null
for run in 1 2; do case $run in 1) list=$C;; 2) list=$R;; esac
  for c in $list; do l=${c%%:*}; r=${c#*:}; bin=$T/bin/adapter-persia-${r%%:*}; r=${r#*:}; w=${r%%:*}; b=${r#*:}
    [ -e $O/facet-$l-r$run.json ] && { echo "STOP: exists"; exit 4; }
    PERSIA_T42_WALK=$w PERSIA_T42_BLOCK=$b $bin profile --dir $IDX --queries $Q --kinds facet --passes 20 --warmup-passes 1 > $O/facet-$l-r$run.json 2>/dev/null || { echo "STOP $l"; exit 3; }
    h=""; for n in f096 f068 f067 f151 f063; do
      h="$h $(PERSIA_T42_WALK=$w PERSIA_T42_BLOCK=$b $bin profile --dir $IDX --queries $T/out/perq/q/$n --kinds facet --passes 20 --warmup-passes 1 2>/dev/null | jq '.rows.facet.latency.p50_ms')" || { echo "STOP $l $n"; exit 3; }; done
    echo "$l r$run facet $(jq -c '.rows.facet.latency | [.p50_ms, .p99_ms, .mean_ms]' $O/facet-$l-r$run.json) heavy$h"
  done
done
$T/machine-state.sh "knob42 done" > /dev/null; echo done
