#!/bin/sh
# 15.2.14: measurement only at a7ed4c2 on the base-shape 200k index. (1) the block cache before and after a row:
# one cold pass from a fresh open (--passes 1 --warmup-passes 0: counters_after_warmup is the open's, then the row's),
# and 20 warm passes, `sorted` and `facet`, r1 and r2; (2) perf record (cycles:u) of the adapter, 100 passes,
# self time (plain build) and frame-pointer call graphs (fp build), each row twice, alternating; (3) the benches twice.
set -u
T=/tmp/persia-wave8/t39; O=$T/out/p14; B=$T/bin
P=/home/tomasito/dev/persia-wt/perf-batch1/benches/compare
IDX=$P/data/work/profile-persia-t33-after; Q=$P/data/msmarco/200k/queries-1.jsonl
chk() { [ "$(du -sb $IDX | cut -f1)" = 84250720 ] || { echo "STOP: index shape changed: $(du -sb $IDX)"; exit 1; }; }
echo "p14 start $(date -Is)"; $T/machine-state.sh "p14 start (a7ed4c2 binaries)"
for r in 1 2; do for row in sorted facet; do
  for mode in cold warm; do chk
    case $mode in cold) a="--passes 1 --warmup-passes 0";; warm) a="--passes 20 --warmup-passes 1";; esac
    n=$row-$mode-r$r; $T/machine-state.sh "before profile $n" > /dev/null
    $B/adapter-persia-head profile --dir $IDX --queries $Q --kinds $row $a > $O/prof/$n.json 2> $O/prof/$n.err; s=$?
    $T/machine-state.sh "after profile $n exit $s" > /dev/null; echo "profile $n exit $s $(date -Is)"; [ $s = 0 ] || exit 2
  done
done; done
for r in 1 2; do for row in sorted facet; do for kind in self fp; do chk
  n=$row-$kind-r$r; d=$O/perf/$n.data; [ -e $d ] && { echo "STOP: $d exists"; exit 4; }
  case $kind in self) bin=$B/adapter-persia-head; cg="";; fp) bin=$B/adapter-persia-fp-head; cg="--call-graph fp";; esac
  $T/machine-state.sh "before perf $n" > /dev/null
  perf record -q -e cycles:u -F 4000 $cg -o $d -- $bin profile --dir $IDX --queries $Q --kinds $row --passes 100 --warmup-passes 1 > $O/perf/$n.json 2> $O/perf/$n.err; s=$?
  $T/machine-state.sh "after perf $n exit $s" > /dev/null; echo "perf $n exit $s $(date -Is)"; [ $s = 0 ] || exit 3
  perf report -i $d --no-children --sort sym -g none --stdio --percent-limit 0.2 2>/dev/null | grep -v '^$' > $O/perf/$n.self.txt
done; done; done
quiet() { n=0; while [ $n -lt 30 ]; do l=$(cut -d' ' -f1 /proc/loadavg); [ "$(echo "$l < 1.0" | bc)" = 1 ] && return; sleep 10; n=$((n+1)); done; echo "load did not settle: $(cat /proc/loadavg)"; }
for r in 1 2; do
  for x in "segment-head:segment_columns/" "keyword_columns-head:search_keyword_columns" "search-head-std:search_relaxed/facets/(fill|fill/plain|top)\$|search_suite/(sorted|facets|term)\$" "search-13seg-head:search_relaxed/facets/(fill|fill/plain|top)\$"; do
    n=${x%%:*}; f=${x#*:}; case $n in search-head-std) bin=$B/search-head; home=$T/criterion-14/std;; *) bin=$B/bench-$n; home=$T/criterion-14/$n;; esac
    quiet; $T/machine-state.sh "before bench $n r$r" > /dev/null
    cd $T && CRITERION_HOME=$home $bin --bench --save-baseline p14-r$r "$f" > $O/bench/$n-r$r.log 2>&1; s=$?
    $T/machine-state.sh "after bench $n r$r exit $s" > /dev/null; echo "bench $n r$r exit $s $(date -Is)"; [ $s = 0 ] || exit 5
  done
done
$T/machine-state.sh "p14 done"; echo "p14 done $(date -Is)"
