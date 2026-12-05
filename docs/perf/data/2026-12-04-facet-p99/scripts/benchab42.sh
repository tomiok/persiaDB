#!/bin/sh
# t42 regression A/B (criterion): benchab42.sh <tag> <label>...: the rows that read slower at the head, each label's bench
# binaries in turn, forward then reverse (two rounds), baselines ab<tag>-<label>-r<round> in criterion-ab<tag>/<bench>.
set -u
T=/tmp/persia-wave8/t42; O=$T/out/benchab; TAG=$1; shift; mkdir -p $O
quiet() { k=0; while [ $k -lt 30 ]; do l=$(cut -d' ' -f1 /proc/loadavg); [ "$(echo "$l < 1.0" | bc)" = 1 ] && return; sleep 10; k=$((k+1)); done; echo "load did not settle: $(cat /proc/loadavg)"; }
C="$*"; R=$(echo $C | tr ' ' '\n' | tac | tr '\n' ' ')
for round in 1 2; do case $round in 1) list=$C;; 2) list=$R;; esac
  for L in $list; do
    for x in "segment:^segment_columns/numeric_key_cursor\$" "search:^(search_suite/sorted|search_relaxed/facets/deep)\$" "blocks:^for_block/decode_into/(64|10)\$"; do
      name=${x%%:*}; filt=${x#*:}; bin=$T/bin/bench-$name-$L; log=$O/$TAG-$name-$L-r$round.log
      [ -x $bin ] || { echo "STOP: no $bin"; exit 2; }; [ -e $log ] && { echo "STOP: $log exists"; exit 4; }
      quiet; $T/machine-state.sh "before benchab $TAG $name $L r$round" > /dev/null
      cd $T && CRITERION_HOME=$T/criterion-ab$TAG/$name $bin --bench --save-baseline ab$TAG-$L-r$round "$filt" > $log 2>&1; s=$?
      $T/machine-state.sh "after benchab $TAG $name $L r$round exit $s" > /dev/null; [ $s = 0 ] || { echo "STOP exit $s"; exit 5; }
    done
    echo "$L r$round done $(date -Is)"
  done
done
