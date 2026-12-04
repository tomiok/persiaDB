#!/bin/sh
# 15.2.39: perf record (cycles:u, frame-pointer call graph) of a frame-pointer adapter over a 200k row, 100 timed
# passes after 1 warm-up, at the embedded API's own cache size; no start delay, so the record covers every lookup
# the process makes. Then the cache's inclusive cycles (fold39.sh) and the lookups (hits + 2 misses, each miss
# looks its key up twice). Usage: perf-rows.sh <phase> <run> <label> <binary> <row>
set -u
T=/tmp/persia-wave8/t39; O=$T/out/perf
P=/home/tomasito/dev/persia-wt/perf-batch1/benches/compare
IDX=$P/data/work/profile-persia-t33-after; Q=$P/data/msmarco/200k/queries-1.jsonl
phase=$1; run=$2; label=$3; bin=$4; row=$5; name=$phase-$row-$label-r$run
[ -x "$bin" ] || { echo "STOP: no binary $bin"; exit 2; }
[ "$(du -sb $IDX | cut -f1)" = 84250720 ] || { echo "STOP: index shape changed: $(du -sb $IDX)"; exit 1; }
[ -e $O/$name.data ] && { echo "STOP: $O/$name.data exists"; exit 4; }
$T/machine-state.sh "before perf $name" > /dev/null
perf record -q -e cycles:u -F 4000 --call-graph fp -o $O/$name.data -- \
  $bin profile --dir $IDX --queries $Q --kinds $row --passes 100 --warmup-passes 1 > $O/$name.json 2> $O/$name.err
s=$?
$T/machine-state.sh "after perf $name exit $s" > /dev/null
[ $s = 0 ] || { echo "STOP: $name failed"; cat $O/$name.err; exit 3; }
$T/fold39.sh $O/$name.data > $O/$name.fold
h=$(grep -A6 counters_after_timed $O/$name.json | grep '"block_cache.hits"' | tr -dc 0-9)
m=$(grep -A6 counters_after_timed $O/$name.json | grep '"block_cache.misses"' | tr -dc 0-9)
lk=$((h + 2 * m))
awk -v lk=$lk -v name=$name '$1=="total"{t=$2} $1!="total"{c[$1]=$2} END{printf "%s lookups %d total_cycles %d compact %d (%.3f%%) %.1f/lookup touch %.1f/lookup get_item %.1f/lookup\n", name, lk, t, c["compact"], 100*c["compact"]/t, c["compact"]/lk, c["touch"]/lk, c["get_item"]/lk}' $O/$name.fold | tee $O/$name.summary
echo "$name exit $s $(date -Is)"
