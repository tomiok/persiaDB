#!/bin/sh
# 15.2.38: per record, the self shares of the leaf's two groups (self-time/<record>.txt) and their cycles per query
# (cycles-per-query.csv): the skip entries' first read (`load_entries` with what it inlines, and the readers it calls
# out of line) and the block cache's per-access work. Usage: groups.sh [record-name filter]
O=/tmp/persia-wave8/t38/out
echo "record,cycles_per_query,entry_path_postings,cursor_reader,read_u32,read_u8,read_u64,entries_group,touch,get_item,sip_write,hash_one,get_mut,retain,lock_contended,cache_group,entries_group_cycles,cache_group_cycles,cache_cycles_per_lookup"
tail -n +2 $O/cycles-per-query.csv | grep "${1:-.}" | while IFS=, read name rest; do
  cpq=$(echo "$rest" | cut -d, -f8); f=$O/self-time/$name.txt
  lk=$(grep "^$name," $O/lookups-transcribed.csv | cut -d, -f2); [ -n "$lk" ] || lk=$(jq -r '((.counters_after_timed["block_cache.hits"] + .counters_after_timed["block_cache.misses"]) - (.counters_after_warmup["block_cache.hits"] + .counters_after_warmup["block_cache.misses"])) / .rows.term.latency.count' $O/perf/$name.json)
  pct() { awk -v s="$1" '/^ *[0-9.]+%/ && index($0, s) {sub(/%/,"",$1); t+=$1} END{printf "%.2f", t+0}' $f; }
  a=$(awk '/^ *[0-9.]+%/ && /Postings>::(load_entries|load_run|check_entry|push_entry|last_of_unread|read_entry|check_pairs)$|Cursor>::shared_run/ {sub(/%/,"",$1); t+=$1} END{printf "%.2f", t+0}' $f); b=$(pct 'Cursor>::reader'); c=$(pct 'Reader>::read_u32'); d=$(pct 'Reader>::read_u8'); e=$(pct 'Reader>::read_u64')
  g=$(pct 'cache::State>::touch'); h=$(pct 'BlockCache>::get_item'); i=$(pct 'Sip13Rounds> as core::hash::Hasher>::write'); j=$(pct 'hash_one::<&persia_engine::segment::read::cache::Key>'); k=$(pct 'cache::Key, persia_engine::segment::read::cache::Entry'); l=$(pct 'cache::Key, u64)>>::retain'); m=$(pct 'Mutex>::lock_contended')
  awk -v n=$name -v q=$cpq -v lk=$lk -v a=$a -v b=$b -v c=$c -v d=$d -v e=$e -v g=$g -v h=$h -v i=$i -v j=$j -v k=$k -v l=$l -v m=$m 'BEGIN{E=a+b+c+d+e; C=g+h+i+j+k+l+m; printf "%s,%d,%s,%s,%s,%s,%s,%.2f,%s,%s,%s,%s,%s,%s,%s,%.2f,%.0f,%.0f,%.0f\n", n,q,a,b,c,d,e,E,g,h,i,j,k,l,m,C,q*E/100,q*C/100,q*C/100/lk}'
done
