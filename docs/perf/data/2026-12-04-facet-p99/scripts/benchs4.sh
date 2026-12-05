#!/bin/sh
# t42 SAMPLE_READS=4 check (criterion): the column benches and the search rows a column read serves, head (hf) and
# s4f alternating hf, s4f, s4f, hf (criterion-s4/<bench>, --save-baseline s4-<side>-r<run>).
set -u
T=/tmp/persia-wave8/t42; O=$T/out/benchs4; mkdir -p $O
quiet() { k=0; while [ $k -lt 30 ]; do l=$(cut -d' ' -f1 /proc/loadavg); [ "$(echo "$l < 1.0" | bc)" = 1 ] && return; sleep 10; k=$((k+1)); done; echo "load did not settle: $(cat /proc/loadavg)"; }
for x in hf:1 s4f:1 s4f:2 hf:2; do side=${x%%:*}; run=${x#*:}
  for y in 'segment:^segment_columns' 'keyword_columns:^search_keyword_columns/' 'search:^(search_suite/(sorted|facets)|search_relaxed/facets/(top|fill))$'; do n=${y%%:*}; f=${y#*:}
    quiet; $T/machine-state.sh "before benchs4 $n $side r$run" > /dev/null
    cd $T && CRITERION_HOME=$T/criterion-s4/$n $T/bin/bench-$n-$side --bench --save-baseline s4-$side-r$run "$f" > $O/$n-$side-r$run.log 2>&1; s=$?
    $T/machine-state.sh "after benchs4 $n $side r$run exit $s" > /dev/null; [ $s = 0 ] || { echo "STOP exit $s"; exit 1; }
  done
  echo "$side r$run done $(date -Is)"
done
