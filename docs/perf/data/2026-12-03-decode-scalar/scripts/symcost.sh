#!/bin/sh
# Per record: the changed functions' self cycles per decoded block (share of the record x cycles per query / 42
# blocks) and per scored document (/ 5 364), from self-time/<record>.txt and cycles-per-query.csv.
O=/tmp/persia-wave8/t35/out
echo "record,cycles_per_query,read_postings_block_pct,load_freqs_pct,read_run_into_pct,read_packed_block_pct,extent_pct,rpb_per_block,lf_per_block,changed_per_doc"
tail -n +2 $O/cycles-per-query.csv | while IFS=, read name rest; do
  cpq=$(echo "$rest" | cut -d, -f8)
  f=$O/self-time/$name.txt
  pct() { awk -v s="$1" '/^ *[0-9.]+%/ && index($0, s) {sub(/%/,"",$1); t+=$1} END{printf "%.2f", t+0}' $f; }
  a=$(pct 'Reader>::read_postings_block'); b=$(pct 'Postings>::load_freqs'); c=$(pct 'read_run_into'); d=$(pct 'Reader>::read_packed_block'); e=$(pct 'Postings>::extent')
  awk -v n=$name -v q=$cpq -v a=$a -v b=$b -v c=$c -v d=$d -v e=$e 'BEGIN{printf "%s,%d,%s,%s,%s,%s,%s,%.0f,%.0f,%.2f\n", n, q, a, b, c, d, e, q*a/100/42, q*(b+c)/100/42, q*(a+b+c)/100/5364}'
done
