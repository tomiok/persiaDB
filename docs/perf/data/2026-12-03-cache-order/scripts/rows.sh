#!/bin/sh
# 15.2.39: `adapter-persia profile` over the 200k `term` and `and` rows (all 200 queries each, 20 timed passes after
# 1 warm-up, as 15.2.38's termrow/) on the base-shape index, at the explicit default capacity (64 MiB) and at the
# embedded API's own size (no option: half the file, at least 64 MiB). Per run, alternating the variants given:
#   rows.sh <phase> <run> <label>=<binary>[,nocompact] ...
# A binary whose label starts with `instr` logs every compaction pass to <out>.passes (PERSIA_T39_LOG).
set -u
T=/tmp/persia-wave8/t39; O=$T/out/prof
P=/home/tomasito/dev/persia-wt/perf-batch1/benches/compare
IDX=$P/data/work/profile-persia-t33-after; Q=$P/data/msmarco/200k/queries-1.jsonl
phase=$1; run=$2; shift 2
for row in term and; do
  for cap in c64m embedded; do
    case $cap in c64m) opt='{"block_cache_bytes":67108864}';; embedded) opt='';; esac
    for v in "$@"; do
      label=${v%%=*}; rest=${v#*=}; bin=${rest%%,*}; mode=; case $rest in *,nocompact) mode=nocompact;; esac
      [ -x "$bin" ] || { echo "STOP: no binary $bin"; exit 2; }
      [ "$(du -sb $IDX | cut -f1)" = 84250720 ] || { echo "STOP: index shape changed: $(du -sb $IDX)"; exit 1; }
      name=$phase-$row-$cap-$label${mode:+-$mode}-r$run
      rm -f $O/$name.passes
      $T/machine-state.sh "before profile $name" > /dev/null
      env ${mode:+PERSIA_T39_NO_COMPACT=1} PERSIA_T39_LOG=$O/$name.passes $bin profile --dir $IDX --queries $Q --kinds $row \
        --passes 20 --warmup-passes 1 ${opt:+--options "$opt"} > $O/$name.json 2> $O/$name.err
      s=$?
      $T/machine-state.sh "after profile $name exit $s" > /dev/null
      echo "$name exit $s $(date -Is) p99 $(grep -m1 p99_ms $O/$name.json | tr -dc '0-9.')"
      [ $s = 0 ] || { echo "STOP: $name failed"; cat $O/$name.err; exit 3; }
    done
  done
done
