#!/bin/sh
# 15.2.35: perf record (cycles:u) of an adapter-persia binary on `from` (term-00114) over the base-shape 200k index
# (profile-persia-t33-after, 84 250 720 bytes), one run; then 15.2.34's derived numbers (the sampled fraction
# corrected, per scored document). Usage: perf-from.sh <tag> <run> <adapter binary> <docs scored> <blocks decoded>
set -u
P=/home/tomasito/dev/persia-wt/perf-batch1/benches/compare
T=/tmp/persia-wave8/t35; O=$T/out
Q=/tmp/persia-wave8/t30/q
tag=$1; run=$2; bin=$3; docs=$4; blocks=$5; id=term-00114
IDX=$P/data/work/profile-persia-t33-after
name=persia-$tag-$id-r$run${PASSES:+-p$PASSES}
[ "$(du -sb $IDX | cut -f1)" = 84250720 ] || { echo "index shape changed: $(du -sb $IDX)"; exit 1; }
$T/machine-state.sh "before perf $name"
perf record -e cycles:u -F 4000 -D 500 -o $O/perf/$name.data -- \
  $bin profile --dir $IDX --queries $Q/$id.jsonl --kinds term --passes ${PASSES:-5000} --warmup-passes 5 \
  > $O/perf/$name.json 2> $O/perf/$name.err
echo "perf $name exit $? $(date -Is)"
$T/machine-state.sh "after perf $name"
d=$O/perf/$name.data
perf report -i $d --no-children --sort sym -g none --stdio --percent-limit 0.25 2>/dev/null | grep -v '^$' > $O/self-time/$name.txt
perf report -i $d --no-children --sort comm -g none --stdio 2>/dev/null | grep -v '^$' > $O/threads/$name.txt
perf script -i $d -F time 2>/dev/null | awk 'NR==1{f=$1} {l=$1} END{printf "%s %s\n", f, l}' > $O/perf/$name.window
$T/derive.sh $name $docs $blocks
