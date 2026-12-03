#!/bin/sh
# 1. Rebuild the after index at the head until it has the base index's shape (84 250 720 bytes: the base's view order),
#    then the counters twice on it. 2. The bound's own effect on latency: the head's adapter on the base index (40-byte
#    Skip entries: the head reads them as one (max_tf, min_norm) pair, the old bound) and on the after index (the
#    pairs), the whole term row (200 queries x 20 passes) and `from` alone (200 passes), alternating, two rounds.
#    Context numbers (the profile subcommand), not measured rows.
set -u
R=/home/tomasito/dev/persia; T=/tmp/persia-wave8/t33; O=$T/out; P=/home/tomasito/dev/persia-wt/perf-batch1/benches/compare
AD=$R/benches/compare/target/release/adapter-persia; Q=$P/data/msmarco/200k/queries-1.jsonl; QF=/tmp/persia-wave8/t30/q/term-00114.jsonl
COUNTERS=$(cat $O/counters-bin-after.txt)
$T/machine-state.sh "before the shape-A rebuild and the bound A/B"
try=1
while [ $try -le 8 ]; do
  rm -rf $P/data/work/profile-persia-t33-after
  $AD trial --config $T/trial-persia-t33-after.config.json --out $O/trial-persia-t33-after.json > $O/trial-after.log 2>&1
  size=$(jq .size_bytes $O/trial-persia-t33-after.json); segs=$(jq .segments.at_query $O/trial-persia-t33-after.json)
  echo "shape try $try segments $segs size $size $(date -Is)"
  [ "$size" = 84250720 ] && break
  try=$((try+1))
done
for i in 1 2; do
  PERSIA_PROFILE_INDEX=$P/data/work/profile-persia-t33-after/bench.persia PERSIA_PROFILE_QUERIES=$Q $R/$COUNTERS --ignored --nocapture --exact counters_on_the_200k_index > $O/counters-after-r$i.txt 2>&1; echo "counters after r$i exit $? $(date -Is)"
done
mkdir -p $O/bound-ab
for i in 1 2; do for idx in base after; do
  $AD profile --dir $P/data/work/profile-persia-t33-$idx --queries $Q --kinds term --passes 20 --warmup-passes 2 > $O/bound-ab/row-$idx-r$i.json 2> $O/bound-ab/row-$idx-r$i.err; echo "row $idx r$i exit $? $(date -Is)"
  $AD profile --dir $P/data/work/profile-persia-t33-$idx --queries $QF --kinds term --passes 200 --warmup-passes 5 > $O/bound-ab/from-$idx-r$i.json 2> $O/bound-ab/from-$idx-r$i.err; echo "from $idx r$i exit $? $(date -Is)"
done; done
$T/machine-state.sh "after the bound A/B"
