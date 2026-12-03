#!/bin/sh
# 15.2.33 "before" at the branch base 3bb1caf: builds (one cargo job at a time), a fresh 200k profile index at the
# base, the counters twice, the hull design probe, then the criterion baselines from the built binary (no cargo after
# "builds done").
set -u
R=/home/tomasito/dev/persia; T=/tmp/persia-wave8/t33; O=$T/out; CG=/tmp/persia-wave8/cg
P=/home/tomasito/dev/persia-wt/perf-batch1/benches/compare
cd $R || exit 1
echo "before start $(date -Is) head $(git rev-parse HEAD)"
$T/machine-state.sh "before builds (base)"
$CG cargo bench -p persia-engine --bench search --no-run > $O/build-bench-before.log 2>&1; echo "bench build exit $? $(date -Is)"
$CG cargo build --release -p persia-cli > $O/build-cli-before.log 2>&1; echo "cli build exit $? $(date -Is)"
$CG cargo build --release --manifest-path benches/compare/Cargo.toml -p adapter-persia > $O/build-adapter-before.log 2>&1; echo "adapter build exit $? $(date -Is)"
$CG cargo test --release -p persia-engine --features test-hooks --test search_counters --test hull_probe --no-run > $O/build-counters-before.log 2>&1; echo "counters build exit $? $(date -Is)"
BENCH=$(grep -o 'target/release/deps/search-[0-9a-f]*' $O/build-bench-before.log | tail -1); echo "$BENCH" > $O/bench-bin-before.txt
COUNTERS=$(grep -o 'target/release/deps/search_counters-[0-9a-f]*' $O/build-counters-before.log | tail -1); echo "$COUNTERS" > $O/counters-bin-before.txt
PROBE=$(grep -o 'target/release/deps/hull_probe-[0-9a-f]*' $O/build-counters-before.log | tail -1)
sha256sum $R/$BENCH $R/$COUNTERS $R/benches/compare/target/release/adapter-persia $R/target/release/persia > $O/binaries-before.sha256
echo "builds done $(date -Is)"
rm -rf $P/data/work/profile-persia-t33-base
$R/benches/compare/target/release/adapter-persia trial --config $T/trial-persia-t33-base.config.json --out $O/trial-persia-t33-base.json > $O/trial-base.log 2>&1; echo "trial base exit $? $(date -Is)"
IDX=$P/data/work/profile-persia-t33-base/bench.persia; Q=$P/data/msmarco/200k/queries-1.jsonl
for i in 1 2; do
  PERSIA_PROFILE_INDEX=$IDX PERSIA_PROFILE_QUERIES=$Q $R/$COUNTERS --ignored --nocapture --exact counters_on_the_200k_index > $O/counters-before-r$i.txt 2>&1; echo "counters before r$i exit $? $(date -Is)"
done
PERSIA_PROFILE_INDEX=$IDX PERSIA_PROFILE_QUERIES=$Q $R/$PROBE --ignored --nocapture --exact hull_probe_on_the_200k_index > $O/hull-probe-base.txt 2>&1; echo "hull probe exit $? $(date -Is)"
n=0; while [ $n -lt 30 ]; do l=$(cut -d' ' -f1 /proc/loadavg); if [ "$(echo "$l < 1.0" | bc)" = 1 ]; then break; fi; sleep 10; n=$((n+1)); done
$T/machine-state.sh "before criterion t33-before baseline"
$R/$BENCH --bench --save-baseline t33-before 'search_single_term_split|search_fixed_cost/term/current/execute|search_top10/|search_relaxed/' > $O/criterion-before.log 2>&1; echo "criterion before exit $? $(date -Is)"
$T/machine-state.sh "after criterion t33-before baseline"
echo "before done $(date -Is)"
