#!/bin/sh
# 15.2.30: perf record (cycles:u, self time by symbol) of each adapter on one query at a time (the ids in the list
# file), then on the whole term row. Usage: perf.sh <run> <ids file>
set -u
R=/home/tomasito/dev/persia
P=/home/tomasito/dev/persia-wt/perf-batch1/benches/compare
O=/tmp/persia-wave8/t30/out
Q=/tmp/persia-wave8/t30/q
MS=/tmp/persia-wave8/t30/machine-state.sh
run=$1; ids=$2
mkdir -p $O/perf $O/self-time $O/threads $O/dso
$MS "before perf run $run"
report() { # engine id run
  d=$O/perf/$1-$2-r$3.data
  perf report -i $d --no-children --sort sym -g none --stdio --percent-limit 0.25 2>/dev/null | grep -v '^$' > $O/self-time/$1-$2-r$3.txt
  perf report -i $d --no-children --sort comm -g none --stdio 2>/dev/null | grep -v '^$' > $O/threads/$1-$2-r$3.txt
  perf report -i $d --no-children --sort dso -g none --stdio 2>/dev/null | grep -v '^$' > $O/dso/$1-$2-r$3.txt
}
for e in ${ENGINES:-persia tantivy}; do
  if [ $e = persia ]; then passes=5000; delay=500; rowpasses=100; else passes=100000; delay=200; rowpasses=500; fi
  while read -r id; do
    [ -z "$id" ] && continue
    perf record -e cycles:u -F 4000 -D $delay -o $O/perf/$e-$id-r$run.data --       $R/benches/compare/target/release/adapter-$e profile --dir $P/data/work/profile-$e-t30 --queries $Q/$id.jsonl --kinds term --passes $passes --warmup-passes 5       > $O/perf/$e-$id-r$run.json 2> $O/perf/$e-$id-r$run.err
    report $e $id $run
  done < $ids
  echo "perf per-query $e run $run done $(date -Is)"
  perf record -e cycles:u -F 4000 -D 1000 -o $O/perf/$e-row-r$run.data --     $R/benches/compare/target/release/adapter-$e profile --dir $P/data/work/profile-$e-t30 --queries $P/data/msmarco/200k/queries-1.jsonl --kinds term --passes 100 --warmup-passes 2     > $O/perf/$e-row-r$run.json 2> $O/perf/$e-row-r$run.err
  report $e row $run
  echo "perf row $e run $run done $(date -Is)"
done
$MS "after perf run $run"
