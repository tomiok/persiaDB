#!/bin/sh
# 15.2.34 "before": builds at the head (one cargo job at a time), then the criterion baselines from the built
# binary (no cargo after "builds done", so source edits cannot leak in), then two perf records on `from`.
set -u
R=/home/tomasito/dev/persia; T=/tmp/persia-wave8/t34; O=$T/out; CG=/tmp/persia-wave8/cg
cd $R || exit 1
echo "before start $(date -Is) head $(git rev-parse HEAD)"
$T/machine-state.sh "session start, before builds"
$CG cargo bench -p persia-engine --bench search --no-run > $O/build-bench.log 2>&1; echo "bench build exit $? $(date -Is)"
$CG cargo build --release --manifest-path benches/compare/Cargo.toml -p adapter-persia > $O/build-adapter-before.log 2>&1; echo "adapter build exit $? $(date -Is)"
$CG cargo test --release -p persia-engine --features test-hooks --test search_counters --no-run > $O/build-counters-before.log 2>&1; echo "counters build exit $? $(date -Is)"
BENCH=$(grep -o 'target/release/deps/search-[0-9a-f]*' $O/build-bench.log | tail -1); echo "bench bin $BENCH"; echo "$BENCH" > $O/bench-bin-before.txt
sha256sum $R/$BENCH $R/benches/compare/target/release/adapter-persia $R/$(grep -o 'target/release/deps/search_counters-[0-9a-f]*' $O/build-counters-before.log | tail -1) > $O/binaries-before.sha256
echo "builds done $(date -Is)"
$T/machine-state.sh "before criterion before-baseline"
$R/$BENCH --bench --save-baseline before 'search_single_term_split|search_fixed_cost/term/current/execute|search_top10/|search_relaxed/' > $O/criterion-before.log 2>&1; echo "criterion before exit $? $(date -Is)"
$T/machine-state.sh "after criterion before-baseline"
$T/perf-from.sh before 1
$T/perf-from.sh before 2
echo "before done $(date -Is)"
