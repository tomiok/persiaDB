#!/bin/sh
# 15.2.33 "after" at the branch head: builds (one cargo job at a time), a fresh 200k profile index at the head (the
# format changed, so the base index cannot be reused), the counters twice, then the criterion run against the
# t33-before baseline from the built binary (no cargo after "builds done").
set -u
R=/home/tomasito/dev/persia; T=/tmp/persia-wave8/t33; O=$T/out; CG=/tmp/persia-wave8/cg
P=/home/tomasito/dev/persia-wt/perf-batch1/benches/compare
cd $R || exit 1
echo "after start $(date -Is) head $(git rev-parse HEAD) dirty $(git status --porcelain crates benches | wc -l)"
$T/machine-state.sh "before builds (after head)"
$CG cargo bench -p persia-engine --bench search --no-run > $O/build-bench-after.log 2>&1; echo "bench build exit $? $(date -Is)"
$CG cargo build --release -p persia-cli > $O/build-cli-after.log 2>&1; echo "cli build exit $? $(date -Is)"
$CG cargo build --release --manifest-path benches/compare/Cargo.toml -p adapter-persia > $O/build-adapter-after.log 2>&1; echo "adapter build exit $? $(date -Is)"
$CG cargo test --release -p persia-engine --features test-hooks --test search_counters --no-run > $O/build-counters-after.log 2>&1; echo "counters build exit $? $(date -Is)"
BENCH=$(grep -o 'target/release/deps/search-[0-9a-f]*' $O/build-bench-after.log | tail -1); echo "$BENCH" > $O/bench-bin-after.txt
COUNTERS=$(grep -o 'target/release/deps/search_counters-[0-9a-f]*' $O/build-counters-after.log | tail -1); echo "$COUNTERS" > $O/counters-bin-after.txt
sha256sum $R/$BENCH $R/$COUNTERS $R/benches/compare/target/release/adapter-persia $R/target/release/persia > $O/binaries-after.sha256
echo "builds done $(date -Is)"
try=1; while [ $try -le 4 ]; do rm -rf $P/data/work/profile-persia-t33-after
$R/benches/compare/target/release/adapter-persia trial --config $T/trial-persia-t33-after.config.json --out $O/trial-persia-t33-after.json > $O/trial-after.log 2>&1; segs=$(jq .segments.at_query $O/trial-persia-t33-after.json); echo "trial after try $try exit $? segments $segs $(date -Is)"; [ "$segs" = 6 ] && break; try=$((try+1)); done
IDX=$P/data/work/profile-persia-t33-after/bench.persia; Q=$P/data/msmarco/200k/queries-1.jsonl
for i in 1 2; do
  PERSIA_PROFILE_INDEX=$IDX PERSIA_PROFILE_QUERIES=$Q $R/$COUNTERS --ignored --nocapture --exact counters_on_the_200k_index > $O/counters-after-r$i.txt 2>&1; echo "counters after r$i exit $? $(date -Is)"
done
n=0; while [ $n -lt 30 ]; do l=$(cut -d' ' -f1 /proc/loadavg); if [ "$(echo "$l < 1.0" | bc)" = 1 ]; then break; fi; sleep 10; n=$((n+1)); done
$T/machine-state.sh "before criterion after (baseline t33-before)"
$R/$BENCH --bench --baseline t33-before 'search_single_term_split|search_fixed_cost/term/current/execute|search_top10/|search_relaxed/' > $O/criterion-after.log 2>&1; echo "criterion after exit $? $(date -Is)"
$T/machine-state.sh "after criterion after"
echo "after done $(date -Is)"
