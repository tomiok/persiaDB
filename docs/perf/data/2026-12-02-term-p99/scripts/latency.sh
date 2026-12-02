#!/bin/sh
# 15.2.30: per-query latency of the harness's term row, one profile process per query (persia and Tantivy adapters at
# head, the harness's exact request), two runs; plus the whole row in one process, two runs. Context numbers (profile).
set -u
R=/home/tomasito/dev/persia
P=/home/tomasito/dev/persia-wt/perf-batch1/benches/compare
O=/tmp/persia-wave8/t30/out
Q=/tmp/persia-wave8/t30/q
MS=/tmp/persia-wave8/t30/machine-state.sh
run=${1:-1}
$MS "before latency run $run"
for e in persia tantivy; do
  csv=$O/latency-$e-r$run.csv
  echo "id,word,count,p50_ms,p95_ms,p99_ms,p999_ms,max_ms,mean_ms,qps" > $csv
  for f in $Q/term-0*.jsonl; do
    id=$(basename $f .jsonl)
    word=$(jq -r '.words[0]' $f)
    $R/benches/compare/target/release/adapter-$e profile --dir $P/data/work/profile-$e-t30 --queries $f --kinds term --passes 200 --warmup-passes 5 2>/dev/null       | jq -r --arg id $id --arg w "$word" '.rows.term | [$id, $w, .latency.count, .latency.p50_ms, .latency.p95_ms, .latency.p99_ms, .latency.p999_ms, .latency.max_ms, .latency.mean_ms, .qps] | @csv' >> $csv
  done
  echo "per-query $e run $run done $(date -Is)"
  $R/benches/compare/target/release/adapter-$e profile --dir $P/data/work/profile-$e-t30 --queries $P/data/msmarco/200k/queries-1.jsonl --kinds term --passes 20 --warmup-passes 2 > $O/row-$e-r$run.json 2> $O/row-$e-r$run.err
  echo "row $e run $run exit $? $(date -Is)"
done
$MS "after latency run $run"
