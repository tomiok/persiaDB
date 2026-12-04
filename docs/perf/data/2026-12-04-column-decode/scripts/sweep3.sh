#!/bin/sh
# t40 sweep 3 (context, the sweep2 binaries): gap 8 / 16 / 32 (sample 8, cap 256; and sample 4 gap 16) against the
# control (always decode): the warm profile of both rows, and the five heaviest facet queries alone, twice
# (forward, reverse).
set -u
/tmp/persia-wave8/t40/machine-state.sh "sweep3 start" > /dev/null 2>&1
C="control:0:0:0 s8g8:8:8:256 s8g16:8:16:256 s8g32:8:32:256 s4g16:4:16:256"
R=$(echo $C | tr ' ' '\n' | tac | tr '\n' ' ')
for run in 1 2; do case $run in 1) list=$C;; 2) list=$R;; esac
  for c in $list; do l=${c%%:*}; r=${c#*:}; s=${r%%:*}; r=${r#*:}; g=${r%%:*}; cap=${r#*:}
    for row in sorted facet; do
      PERSIA_T40_SAMPLE=$s PERSIA_T40_GAP=$g PERSIA_T40_CAP=$cap /tmp/persia-wave8/t40/bin/adapter-persia-sweep2 profile --dir /home/tomasito/dev/persia-wt/perf-batch1/benches/compare/data/work/profile-persia-t33-after --queries /home/tomasito/dev/persia-wt/perf-batch1/benches/compare/data/msmarco/200k/queries-1.jsonl --kinds $row --passes 20 --warmup-passes 1 > /tmp/persia-wave8/t40/out/sweep3/$row-$l-r$run.json 2>/dev/null || { echo STOP; exit 1; }
      echo "$row $l r$run $(jq -c '.rows[] .latency | [.p50_ms, .p99_ms, .mean_ms]' /tmp/persia-wave8/t40/out/sweep3/$row-$l-r$run.json)"
    done
    h=""; for n in f096 f068 f067 f151 f063; do
      h="$h $(PERSIA_T40_SAMPLE=$s PERSIA_T40_GAP=$g PERSIA_T40_CAP=$cap /tmp/persia-wave8/t40/bin/adapter-persia-sweep2 profile --dir /home/tomasito/dev/persia-wt/perf-batch1/benches/compare/data/work/profile-persia-t33-after --queries /tmp/persia-wave8/t40/out/perq/q/$n --kinds facet --passes 20 --warmup-passes 1 2>/dev/null | jq '.rows.facet.latency.p50_ms')"; done
    echo "heavy $l r$run$h"
  done
done
echo done
