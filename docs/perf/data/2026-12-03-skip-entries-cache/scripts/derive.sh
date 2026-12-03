#!/bin/sh
# The derived numbers of one record: classify + one cycles-per-query.csv line (15.2.34's columns).
# Usage: derive.sh <record name> <docs scored> <blocks decoded>
set -u
T=/tmp/persia-wave8/t38; O=$T/out; name=$1; docs=$2; blocks=$3
[ -f $O/cycles-per-query.csv ] || echo "record,samples,events,timed_queries,mean_ms,sampled_s,timed_s,sampled_fraction,cycles_per_query,docs_scored,blocks_decoded,cycles_per_doc,score_per_doc,heap_per_doc,collect_per_doc,decode_per_doc,decode_per_block,bound_per_doc,page_per_doc,alloc_per_doc,other_per_doc" > $O/cycles-per-query.csv
[ -f $O/classified.csv ] || echo "label,samples,events,listed,total,score,heap,collect,decode,bound,dict,exec,page,alloc,other" > $O/classified.csv
samples=$(grep '^# Samples:' $O/self-time/$name.txt | awk '{print $3}')
events=$(grep '^# Event count' $O/self-time/$name.txt | awk '{print $5}')
mean=$(jq -r '.rows.term.latency.mean_ms' $O/perf/$name.json)
read first last < $O/perf/$name.window
awk -v label=$name -f $T/classify.awk $O/self-time/$name.txt > $O/perf/$name.classified
cat $O/perf/$name.classified >> $O/classified.csv
awk -v name=$name -v samples=$samples -v events=$events -v mean=$mean -v first=$first -v last=$last -v docs=$docs -v blocks=$blocks -v passes=${PASSES:-5000} \
  -v cls="$(cat $O/perf/$name.classified)" 'BEGIN{
    n=split(cls, c, ","); # label,samples,events,listed,total,score,heap,collect,decode,bound,dict,exec,page,alloc,other
    sampled=last-first; timed=passes*mean/1000; frac=sampled/timed; cpq=events/(frac*passes); cpd=cpq/docs;
    printf "%s,%s,%s,%d,%.4f,%.3f,%.3f,%.2f,%.0f,%d,%d,%.1f,%.1f,%.1f,%.1f,%.1f,%.0f,%.1f,%.1f,%.1f,%.1f\n", name, samples, events, passes, mean, sampled, timed, frac, cpq, docs, blocks, cpd, cpd*c[6]/100, cpd*c[7]/100, cpd*c[8]/100, cpd*c[9]/100, cpq*c[9]/100/blocks, cpd*c[10]/100, cpd*c[13]/100, cpd*c[14]/100, cpd*c[15]/100 }' >> $O/cycles-per-query.csv
tail -1 $O/cycles-per-query.csv
