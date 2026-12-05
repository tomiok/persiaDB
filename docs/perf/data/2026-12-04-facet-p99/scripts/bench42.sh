#!/bin/sh
# t42 criterion runs: bench42.sh <baseline name> <binary label> (bin/bench-<name>-<label>), one CRITERION_HOME per bench
# binary (criterion/<name>), --save-baseline <baseline name>. Waits for the 1-minute load to fall below 1.0 first.
# segment: segment_columns/* and segment_columns_sparse/*; keyword_columns: search_keyword_columns/*; search:
# search_suite/{facets,sorted}, search_relaxed/facets/*, search_single_term_split/w3/{next,collect},
# search_fixed_cost/term/current/execute; blocks (persia-format): for_block/decode_into/*.
set -u
T=/tmp/persia-wave8/t42; O=$T/out/bench; BL=$1; L=$2
quiet() { k=0; while [ $k -lt 30 ]; do l=$(cut -d' ' -f1 /proc/loadavg); [ "$(echo "$l < 1.0" | bc)" = 1 ] && return; sleep 10; k=$((k+1)); done; echo "load did not settle: $(cat /proc/loadavg)"; }
echo "bench42 $BL ($L) start $(date -Is)"
for x in "segment:^segment_columns" "keyword_columns:^search_keyword_columns/" "search:^(search_suite/(facets|sorted)\$|search_relaxed/facets/|search_single_term_split/w3/(next|collect)\$|search_fixed_cost/term/current/execute\$)" "blocks:^for_block/decode_into/"; do
  name=${x%%:*}; filt=${x#*:}; bin=$T/bin/bench-$name-$L; log=$O/$name-$BL.log
  [ -x $bin ] || { echo "STOP: no $bin"; exit 2; }
  [ -e $log ] && { echo "STOP: $log exists"; exit 4; }
  quiet; $T/machine-state.sh "before bench $name $BL ($L)" > /dev/null
  cd $T && CRITERION_HOME=$T/criterion/$name $bin --bench --save-baseline $BL "$filt" > $log 2>&1; s=$?
  $T/machine-state.sh "after bench $name $BL ($L) exit $s" > /dev/null; echo "bench $name $BL exit $s $(date -Is) $(grep -c 'time:' $log) benches"; [ $s = 0 ] || exit 5
done
echo "bench42 $BL done $(date -Is)"
