#!/bin/sh
# 15.2.34 "after": builds at the branch head (one cargo job at a time), the criterion after-run against the saved
# `before` baseline, two perf records on `from`, the counters test on the 200k profile index. No cargo after
# "builds done".
set -u
R=/home/tomasito/dev/persia; T=/tmp/persia-wave8/t34; O=$T/out; CG=/tmp/persia-wave8/cg
P=/home/tomasito/dev/persia-wt/perf-batch1/benches/compare
cd $R || exit 1
echo "after start $(date -Is) head $(git rev-parse HEAD) dirty $(git status --porcelain crates benches | wc -l)"
$T/machine-state.sh "after: before builds"
$CG cargo bench -p persia-engine --bench search --no-run > $O/build-bench-after.log 2>&1; echo "bench build exit $? $(date -Is)"
$CG cargo build --release --manifest-path benches/compare/Cargo.toml -p adapter-persia > $O/build-adapter-after.log 2>&1; echo "adapter build exit $? $(date -Is)"
$CG cargo test --release -p persia-engine --features test-hooks --test search_counters --no-run > $O/build-counters-after.log 2>&1; echo "counters build exit $? $(date -Is)"
BENCH=$(grep -o 'target/release/deps/search-[0-9a-f]*' $O/build-bench-after.log | tail -1); echo "$BENCH" > $O/bench-bin-after.txt
COUNTERS=$(grep -o 'target/release/deps/search_counters-[0-9a-f]*' $O/build-counters-after.log | tail -1); echo "$COUNTERS" > $O/counters-bin-after.txt
sha256sum $R/$BENCH $R/benches/compare/target/release/adapter-persia $R/$COUNTERS > $O/binaries-after.sha256
echo "builds done $(date -Is)"
# let the machine cool a little after the builds, as the before run had: wait for the 1-minute load under 1.0
i=0; while [ $i -lt 30 ] && [ "$(cut -d' ' -f1 /proc/loadavg | cut -d. -f1)" -ge 1 ]; do sleep 10; i=$((i+1)); done
$T/machine-state.sh "before criterion after-run"
$R/$BENCH --bench --baseline before 'search_single_term_split|search_fixed_cost/term/current/execute|search_top10/|search_relaxed/' > $O/criterion-after.log 2>&1; echo "criterion after exit $? $(date -Is)"
$T/machine-state.sh "after criterion after-run"
$T/perf-from.sh after 1
$T/perf-from.sh after 2
$T/machine-state.sh "before counters on the 200k index"
PERSIA_PROFILE_INDEX=$P/data/work/profile-persia-t30/bench.persia PERSIA_PROFILE_QUERIES=$P/data/msmarco/200k/queries-1.jsonl \
  $R/$COUNTERS --ignored --nocapture --exact counters_on_the_200k_index > $O/counters-persia-after-r1.txt 2>&1; echo "counters 200k exit $? $(date -Is)"
$T/machine-state.sh "after counters on the 200k index"
echo "after done $(date -Is)"
