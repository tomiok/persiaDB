#!/bin/sh
# t42 final regression A/B (criterion): base and the final head (hf2, cb8390e), base, hf2, hf2, base; the rows that read
# slower in the single after run (criterion-ab5/<bench>, --save-baseline ab5-<side>-r<run>). <suffix> picks the
# binaries (empty: plain; -align: every function 64-byte aligned).
set -u
T=/tmp/persia-wave8/t42; O=$T/out/benchab5$1; SUF=$1; mkdir -p $O
quiet() { k=0; while [ $k -lt 30 ]; do l=$(cut -d' ' -f1 /proc/loadavg); [ "$(echo "$l < 1.0" | bc)" = 1 ] && return; sleep 10; k=$((k+1)); done; echo "load did not settle: $(cat /proc/loadavg)"; }
for x in base:1 hf2:1 hf2:2 base:2; do side=${x%%:*}; run=${x#*:}
  for y in 'keyword_columns:^search_keyword_columns/sort_price$' 'search:^(search_relaxed/facets/deep|search_single_term_split/w3/next|search_suite/sorted)$'; do n=${y%%:*}; f=${y#*:}
    quiet; $T/machine-state.sh "before benchab5$SUF $n $side r$run" > /dev/null
    cd $T && CRITERION_HOME=$T/criterion-ab5$SUF/$n $T/bin/bench-$n-$side$SUF --bench --save-baseline ab5-$side-r$run "$f" > $O/$n-$side-r$run.log 2>&1; s=$?
    $T/machine-state.sh "after benchab5$SUF $n $side r$run exit $s" > /dev/null; [ $s = 0 ] || { echo "STOP exit $s"; exit 1; }
  done
  echo "$side r$run done $(date -Is)"
done
