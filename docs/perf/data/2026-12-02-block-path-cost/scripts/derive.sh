#!/bin/sh
# The derived numbers of one record (what perf-from.sh computes after recording): classify + cycles-per-query line.
set -u
T=/tmp/persia-wave8/t34; O=$T/out; name=$1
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
