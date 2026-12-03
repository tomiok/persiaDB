#!/bin/sh
# 15.2.38: the method's `decode` column (classify.awk, 15.2.34's) with the whole skip-entry path counted in it: the
# entry-path symbols classify.awk leaves in `other` (check_entry, push_entry, last_of_unread, read_entry,
# check_pairs, Reader::read_u8/u32/u64) added, per scored document (5 364) and per decoded block (42).
O=/tmp/persia-wave8/t38/out
echo "record,decode_per_doc,entry_path_outside_decode_pct,decode_whole_per_doc,decode_whole_per_block,bound_per_doc"
tail -n +2 $O/cycles-per-query.csv | while IFS=, read name s e tq m ss ts fr cpq docs blocks cpd sc hp co dec decb bnd rest; do
  x=$(awk '/^ *[0-9.]+%/ && /Postings>::(check_entry|push_entry|last_of_unread|read_entry|check_pairs)$|Reader>::read_u(8|32|64)$/ {sub(/%/,"",$1); t+=$1} END{printf "%.2f", t+0}' $O/self-time/$name.txt)
  awk -v n=$name -v cpq=$cpq -v d=$dec -v x=$x -v b=$bnd 'BEGIN{w=d+cpq*x/100/5364; printf "%s,%s,%s,%.1f,%.0f,%s\n", n, d, x, w, w*5364/42, b}'
done
