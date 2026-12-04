#!/bin/sh
# t40 (context): each facet query alone, 20 passes after 1 warm-up, sweep2 adapter at control (always decode) and at
# s8g4c256, alternating per query; p50 per query.
set -u
grep '"kind":"facet"' /home/tomasito/dev/persia-wt/perf-batch1/benches/compare/data/msmarco/200k/queries-1.jsonl | split -l 1 -d -a 3 - /tmp/persia-wave8/t40/out/perq/q/f
/tmp/persia-wave8/t40/machine-state.sh "perq start" > /dev/null
for f in /tmp/persia-wave8/t40/out/perq/q/f*; do n=${f##*/}
  for c in control:0:0:0 rule:8:4:256; do l=${c%%:*}; r=${c#*:}; s=${r%%:*}; r=${r#*:}; g=${r%%:*}; cap=${r#*:}
    PERSIA_T40_SAMPLE=$s PERSIA_T40_GAP=$g PERSIA_T40_CAP=$cap /tmp/persia-wave8/t40/bin/adapter-persia-sweep2 profile --dir /home/tomasito/dev/persia-wt/perf-batch1/benches/compare/data/work/profile-persia-t33-after --queries $f --kinds facet --passes 20 --warmup-passes 1 > /tmp/persia-wave8/t40/out/perq/$n-$l.json 2>/dev/null || { echo "STOP $n $l"; exit 1; }
  done
  echo "$n $(jq -r .words[0] $f) $(jq '.rows.facet.latency.p50_ms' /tmp/persia-wave8/t40/out/perq/$n-control.json) $(jq '.rows.facet.latency.p50_ms' /tmp/persia-wave8/t40/out/perq/$n-rule.json)"
done > /tmp/persia-wave8/t40/out/perq/perq.txt
/tmp/persia-wave8/t40/machine-state.sh "perq done" > /dev/null; echo done
