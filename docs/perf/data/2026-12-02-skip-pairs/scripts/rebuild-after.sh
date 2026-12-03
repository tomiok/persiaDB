#!/bin/sh
# Rebuild the after profile index (the first build ended at 13 segments: the count depends on when background merges
# land before the close) until it has the base's 6, at most 4 tries; each try's segment count is logged. Then the
# counters twice on it. Binaries are the after chain's (no rebuild).
set -u
R=/home/tomasito/dev/persia; T=/tmp/persia-wave8/t33; O=$T/out
P=/home/tomasito/dev/persia-wt/perf-batch1/benches/compare
COUNTERS=$(cat $O/counters-bin-after.txt)
IDX=$P/data/work/profile-persia-t33-after/bench.persia; Q=$P/data/msmarco/200k/queries-1.jsonl
$T/machine-state.sh "before rebuilding the after index"
try=1
while [ $try -le 4 ]; do
  rm -rf $P/data/work/profile-persia-t33-after
  $R/benches/compare/target/release/adapter-persia trial --config $T/trial-persia-t33-after.config.json --out $O/trial-persia-t33-after-try$try.json > $O/trial-after-try$try.log 2>&1
  segs=$(jq '.segments.at_query' $O/trial-persia-t33-after-try$try.json)
  echo "try $try exit $? segments $segs size $(jq '.size_bytes' $O/trial-persia-t33-after-try$try.json) $(date -Is)"
  [ "$segs" = 6 ] && break
  try=$((try+1))
done
cp $O/trial-persia-t33-after-try$try.json $O/trial-persia-t33-after.json
for i in 1 2; do
  PERSIA_PROFILE_INDEX=$IDX PERSIA_PROFILE_QUERIES=$Q $R/$COUNTERS --ignored --nocapture --exact counters_on_the_200k_index > $O/counters-after-r$i.txt 2>&1; echo "counters after r$i exit $? $(date -Is)"
done
$T/machine-state.sh "after rebuilding the after index and its counters"
