#!/bin/sh
# 15.2.35 "after" at the branch head: builds (one cargo job at a time; no cargo after "builds done"), the counters
# twice on the base-shape index, criterion against t35-before, two perf records of `from` (15.2.34's method), then
# the long context records alternating base and head (labelled context).
set -u
R=/home/tomasito/dev/persia; T=/tmp/persia-wave8/t35; O=$T/out; CG=/tmp/persia-wave8/cg
P=/home/tomasito/dev/persia-wt/perf-batch1/benches/compare
cd $R || exit 1
H=$(git rev-parse --short HEAD)
echo "after start $(date -Is) head $(git rev-parse HEAD) dirty $(git status --porcelain --untracked-files=no | wc -l)"
$T/machine-state.sh "before builds (head $H)"
$CG cargo bench -p persia-engine --bench search --no-run > $O/build-bench-head.log 2>&1; echo "bench build exit $? $(date -Is)"
$CG cargo build --release --manifest-path benches/compare/Cargo.toml -p adapter-persia > $O/build-adapter-head.log 2>&1; echo "adapter build exit $? $(date -Is)"
$CG cargo test --release -p persia-engine --features test-hooks --test search_counters --no-run > $O/build-counters-head.log 2>&1; echo "counters build exit $? $(date -Is)"
BENCH=$(grep -o '[^ (]*release/deps/search-[0-9a-f]*' $O/build-bench-head.log | tail -1)
COUNTERS=$(grep -o '[^ (]*release/deps/search_counters-[0-9a-f]*' $O/build-counters-head.log | tail -1)
cp $BENCH $T/bin/search-$H; cp $R/benches/compare/target/release/adapter-persia $T/bin/adapter-persia-$H; cp $COUNTERS $T/bin/counters-$H
(cd $T/bin && sha256sum search-$H adapter-persia-$H counters-$H) > $O/binaries-$H.sha256
echo "builds done $(date -Is)"; cat $O/binaries-$H.sha256
IDX=$P/data/work/profile-persia-t33-after; Q=$P/data/msmarco/200k/queries-1.jsonl
echo "index $(du -sb $IDX)"
for i in 1 2; do
  $T/machine-state.sh "before counters $H r$i"
  PERSIA_PROFILE_INDEX=$IDX/bench.persia PERSIA_PROFILE_QUERIES=$Q $T/bin/counters-$H --ignored --nocapture --exact counters_on_the_200k_index > $O/counters-$H-r$i.txt 2>&1; echo "counters $H r$i exit $? $(date -Is)"
done
n=0; while [ $n -lt 30 ]; do l=$(cut -d' ' -f1 /proc/loadavg); if [ "$(echo "$l < 1.0" | bc)" = 1 ]; then break; fi; sleep 10; n=$((n+1)); done
$T/machine-state.sh "before criterion $H against t35-before"
cd $T && CRITERION_HOME=$T/criterion $T/bin/search-$H --bench --baseline t35-before 'search_single_term_split|search_fixed_cost/term/current/execute|search_top10/|search_relaxed/' > $O/criterion-after-$H.log 2>&1; echo "criterion after exit $? $(date -Is)"
$T/machine-state.sh "after criterion $H"
$T/perf-from.sh $H 1 $T/bin/adapter-persia-$H 5364 42
$T/perf-from.sh $H 2 $T/bin/adapter-persia-$H 5364 42
for i in 1 2; do
  PASSES=50000 $T/perf-from.sh base-ab$i 1 $T/bin/adapter-persia-base 5364 42
  PASSES=50000 $T/perf-from.sh $H-ab$i 1 $T/bin/adapter-persia-$H 5364 42
done
$T/machine-state.sh "after chain done"
echo "after done $(date -Is)"
