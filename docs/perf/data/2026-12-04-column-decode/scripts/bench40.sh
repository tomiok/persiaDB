#!/bin/sh
# t40 criterion runs: bench40.sh <baseline name> <binary label> (bin/bench-<name>-<label>), one CRITERION_HOME per bench
# binary (criterion/<name>), --save-baseline <baseline name>. Waits for the 1-minute load to fall below 1.0 first.
# segment: segment_columns/* and segment_columns_sparse/* (new, 15.2.15); keyword_columns: search_keyword_columns/*;
# search: search_top10/*, search_relaxed/*, search_suite/{sorted,facets,term}, search_single_term_split/w3/{next,collect},
# search_fixed_cost/term/current/execute.
set -u
T=/tmp/persia-wave8/t40; O=$T/out/bench; BL=$1; L=$2
quiet() { k=0; while [ $k -lt 30 ]; do l=$(cut -d' ' -f1 /proc/loadavg); [ "$(echo "$l < 1.0" | bc)" = 1 ] && return; sleep 10; k=$((k+1)); done; echo "load did not settle: $(cat /proc/loadavg)"; }
echo "bench40 $BL ($L) start $(date -Is)"
for x in "segment:^segment_columns" "keyword_columns:^search_keyword_columns/" "search:^(search_top10/|search_relaxed/|search_suite/(sorted|facets|term)\$|search_single_term_split/w3/(next|collect)\$|search_fixed_cost/term/current/execute\$)"; do
  name=${x%%:*}; filt=${x#*:}; bin=$T/bin/bench-$name-$L; log=$O/$name-$BL.log
  [ -x $bin ] || { echo "STOP: no $bin"; exit 2; }
  [ -e $log ] && { echo "STOP: $log exists"; exit 4; }
  quiet; $T/machine-state.sh "before bench $name $BL ($L)" > /dev/null
  cd $T && CRITERION_HOME=$T/criterion/$name $bin --bench --save-baseline $BL "$filt" > $log 2>&1; s=$?
  $T/machine-state.sh "after bench $name $BL ($L) exit $s" > /dev/null; echo "bench $name $BL exit $s $(date -Is) $(grep -c 'time:' $log) benches"; [ $s = 0 ] || exit 5
done
echo "bench40 $BL done $(date -Is)"
