#!/bin/sh
# 15.2.38 attribution (context records, not the method's): perf record with DWARF call graphs of an adapter-persia
# binary on `from` (term-00114), base-shape index; then inclusive shares per symbol and the callers of the cache's and
# the skip entries' symbols. Usage: callgraph.sh <tag> <run> <adapter binary>
set -u
P=/home/tomasito/dev/persia-wt/perf-batch1/benches/compare
T=/tmp/persia-wave8/t38; O=$T/out/callgraph; Q=/tmp/persia-wave8/t30/q
tag=$1; run=$2; bin=$3; id=term-00114; name=persia-$tag-$id-cg-r$run
IDX=$P/data/work/profile-persia-t33-after
[ "$(du -sb $IDX | cut -f1)" = 84250720 ] || { echo "index shape changed: $(du -sb $IDX)"; exit 1; }
[ -x "$bin" ] || { echo "no binary $bin"; exit 2; }
$T/machine-state.sh "before callgraph $name"
perf record -e cycles:u -F 1000 -D 500 --call-graph dwarf,16384 -o $O/$name.data -- \
  $bin profile --dir $IDX --queries $Q/$id.jsonl --kinds term --passes 30000 --warmup-passes 5 > $O/$name.json 2> $O/$name.err
echo "callgraph $name exit $? $(date -Is)"
$T/machine-state.sh "after callgraph $name"
perf report -i $O/$name.data --children --sort sym -g none --stdio --percent-limit 0.5 2>/dev/null | grep -v '^$' > $O/$name.children.txt
for s in 'BlockCache>::get_item' 'Postings>::load_entries' 'Cursor>::reader' 'read_u32' 'Mutex>::lock_contended' 'Stream>::block'; do
  echo "=== callers of $s"
  perf report -i $O/$name.data --no-children --sort sym -g caller,0.5,callee,function,percent --stdio 2>/dev/null \
    | awk -v s="$s" '/^ +[0-9.]+%/{p = index($0, s) > 0} p' | head -80
done > $O/$name.callers.txt
echo "callgraph $name reports done $(date -Is)"
