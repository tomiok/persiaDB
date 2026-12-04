#!/bin/sh
# 15.2.14 (run inline in the session, this file holds the same command): the counting adapter (instr14.patch) over 1
# and 3 passes of `sorted` and `facet` from a cold open, r1 and r2; per warm query = (3 passes - 1 pass) / 400.
T=/tmp/persia-wave8/t39; O=$T/out/p14/count; mkdir -p $O; P=/home/tomasito/dev/persia-wt/perf-batch1/benches/compare; IDX=$P/data/work/profile-persia-t33-after; Q=$P/data/msmarco/200k/queries-1.jsonl
for r in 1 2; do for row in sorted facet; do for np in 1 3; do [ "$(du -sb $IDX | cut -f1)" = 84250720 ] || exit 1; n=$row-p$np-r$r; rm -f $O/$n.log; $T/machine-state.sh "before count $n" >/dev/null; PERSIA_T14_LOG=$O/$n.log $T/bin/adapter-persia-instr14 profile --dir $IDX --queries $Q --kinds $row --passes $np --warmup-passes 0 > $O/$n.json 2>$O/$n.err; s=$?; $T/machine-state.sh "after count $n exit $s" >/dev/null; echo "$n exit $s $(cat $O/$n.log)"; done; done; done | tee $O/summary.txt
