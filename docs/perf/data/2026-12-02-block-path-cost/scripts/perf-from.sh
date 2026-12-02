#!/bin/sh
# 15.2.34: perf record (cycles:u) of adapter-persia on `from` (term-00114), one run; then the derived numbers of
# docs/perf/2026-12-02-term-p99.md §1 (the sampled fraction corrected). Usage: perf-from.sh <tag> <run>
set -u
R=/home/tomasito/dev/persia
P=/home/tomasito/dev/persia-wt/perf-batch1/benches/compare
O=/tmp/persia-wave8/t34/out
Q=/tmp/persia-wave8/t30/q
T=/tmp/persia-wave8/t34
tag=$1; run=$2; id=term-00114
name=persia-$tag-$id-r$run
$T/machine-state.sh "before perf $name"
perf record -e cycles:u -F 4000 -D 500 -o $O/perf/$name.data -- \
  $R/benches/compare/target/release/adapter-persia profile --dir $P/data/work/profile-persia-t30 --queries $Q/$id.jsonl --kinds term --passes 5000 --warmup-passes 5 \
  > $O/perf/$name.json 2> $O/perf/$name.err
echo "perf $name exit $? $(date -Is)"
$T/machine-state.sh "after perf $name"
d=$O/perf/$name.data
perf report -i $d --no-children --sort sym -g none --stdio --percent-limit 0.25 2>/dev/null | grep -v '^$' > $O/self-time/$name.txt
perf report -i $d --no-children --sort comm -g none --stdio 2>/dev/null | grep -v '^$' > $O/threads/$name.txt
perf script -i $d -F time 2>/dev/null | awk 'NR==1{f=$1} {l=$1} END{printf "%s %s\n", f, l}' > $O/perf/$name.window
samples=$(grep '^# Samples:' $O/self-time/$name.txt | awk '{print $3}')
events=$(grep '^# Event count' $O/self-time/$name.txt | awk '{print $5}')
mean=$(jq -r '.rows.term.latency.mean_ms' $O/perf/$name.json)
read first last < $O/perf/$name.window
awk -v label=$name -f $T/classify.awk $O/self-time/$name.txt > $O/perf/$name.classified
awk -v name=$name -v samples=$samples -v events=$events -v mean=$mean -v first=$first -v last=$last -v docs=39734 -v blocks=312 \
  -v cls="$(cat $O/perf/$name.classified)" 'BEGIN{
    n=split(cls, c, ","); # label,samples,events,listed,total,score,heap,collect,decode,bound,dict,exec,page,alloc,other
    sampled=last-first; timed=5000*mean/1000; frac=sampled/timed; cpq=events/(frac*5000); cpd=cpq/docs;
    printf "%s,%s,%s,5000,%.4f,%.3f,%.3f,%.2f,%.0f,%d,%d,%.1f,%.1f,%.1f,%.1f,%.1f,%.0f,%.1f,%.1f,%.1f,%.1f\n", name, samples, events, mean, sampled, timed, frac, cpq, docs, blocks, cpd, cpd*c[6]/100, cpd*c[7]/100, cpd*c[8]/100, cpd*c[9]/100, cpq*c[9]/100/blocks, cpd*c[10]/100, cpd*c[13]/100, cpd*c[14]/100, cpd*c[15]/100 }' >> $O/cycles-per-query.csv
tail -1 $O/cycles-per-query.csv
