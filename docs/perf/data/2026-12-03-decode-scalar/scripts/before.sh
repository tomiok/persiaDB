#!/bin/sh
# 15.2.35 "before" at origin/main 105750a (15.2.33 merged), built in a worktree with its own target dir (one cargo job
# at a time), so the base binaries stay for later A/B. Then the counters twice on the base-shape index, the criterion
# baseline t35-before, and two perf records of `from`. No cargo after "builds done".
set -u
W=/home/tomasito/dev/persia-wt/t35-base; T=/tmp/persia-wave8/t35; O=$T/out; CG=/tmp/persia-wave8/cg
P=/home/tomasito/dev/persia-wt/perf-batch1/benches/compare
export CARGO_TARGET_DIR=$T/target-base
cd $W || exit 1
echo "before start $(date -Is) head $(git rev-parse HEAD) dirty $(git status --porcelain | wc -l)"
$T/machine-state.sh "before builds (base 105750a)"
$CG cargo bench -p persia-engine --bench search --no-run > $O/build-bench-base.log 2>&1; echo "bench build exit $? $(date -Is)"
$CG cargo build --release --manifest-path benches/compare/Cargo.toml -p adapter-persia > $O/build-adapter-base.log 2>&1; echo "adapter build exit $? $(date -Is)"
$CG cargo test --release -p persia-engine --features test-hooks --test search_counters --no-run > $O/build-counters-base.log 2>&1; echo "counters build exit $? $(date -Is)"
BENCH=$(grep -o '/[^ ]*/release/deps/search-[0-9a-f]*' $O/build-bench-base.log | tail -1)
COUNTERS=$(grep -o '/[^ ]*/release/deps/search_counters-[0-9a-f]*' $O/build-counters-base.log | tail -1)
cp $BENCH $T/bin/search-base; cp $CARGO_TARGET_DIR/release/adapter-persia $T/bin/adapter-persia-base; cp $COUNTERS $T/bin/counters-base
(cd $T/bin && sha256sum search-base adapter-persia-base counters-base) > $O/binaries-base.sha256
echo "builds done $(date -Is)"; cat $O/binaries-base.sha256
IDX=$P/data/work/profile-persia-t33-after; Q=$P/data/msmarco/200k/queries-1.jsonl
echo "index $(du -sb $IDX)"
for i in 1 2; do
  $T/machine-state.sh "before counters base r$i"
  PERSIA_PROFILE_INDEX=$IDX/bench.persia PERSIA_PROFILE_QUERIES=$Q $T/bin/counters-base --ignored --nocapture --exact counters_on_the_200k_index > $O/counters-base-r$i.txt 2>&1; echo "counters base r$i exit $? $(date -Is)"
done
n=0; while [ $n -lt 30 ]; do l=$(cut -d' ' -f1 /proc/loadavg); if [ "$(echo "$l < 1.0" | bc)" = 1 ]; then break; fi; sleep 10; n=$((n+1)); done
$T/machine-state.sh "before criterion t35-before baseline"
cd $T && CRITERION_HOME=$T/criterion $T/bin/search-base --bench --save-baseline t35-before 'search_single_term_split|search_fixed_cost/term/current/execute|search_top10/|search_relaxed/' > $O/criterion-before.log 2>&1; echo "criterion before exit $? $(date -Is)"
$T/machine-state.sh "after criterion t35-before baseline"
echo "before builds+criterion done $(date -Is)"
$T/perf-from.sh base 1 $T/bin/adapter-persia-base 5364 42
$T/perf-from.sh base 2 $T/bin/adapter-persia-base 5364 42
$T/machine-state.sh "before chain done"
echo "before done $(date -Is)"
