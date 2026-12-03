#!/bin/sh
# 15.2.38 "after" at the head d96ded1 (both causes), built in the main checkout (its own target dir), then the
# same steps as before.sh: counters twice, criterion against t38-before, two perf records of `from`.
set -u
W=/home/tomasito/dev/persia; T=/tmp/persia-wave8/t38; O=$T/out; CG=/tmp/persia-wave8/cg
P=/home/tomasito/dev/persia-wt/perf-batch1/benches/compare
export CARGO_TARGET_DIR=/home/tomasito/dev/persia/target
cd $W || exit 1
touch $O/after.stamp
echo "after start $(date -Is) head $(git rev-parse HEAD) dirty $(git status --porcelain | wc -l)"
$T/machine-state.sh "before builds (head d96ded1)"
$CG cargo bench -p persia-engine --bench search --no-run > $O/build-bench-head.log 2>&1; s=$?; echo "bench build exit $s $(date -Is)"; [ $s = 0 ] || exit 4
$CG cargo build --release --manifest-path benches/compare/Cargo.toml -p adapter-persia > $O/build-adapter-head.log 2>&1; s=$?; echo "adapter build exit $s $(date -Is)"; [ $s = 0 ] || exit 4
$CG cargo test --release -p persia-engine --features test-hooks --test search_counters --no-run > $O/build-counters-head.log 2>&1; s=$?; echo "counters build exit $s $(date -Is)"; [ $s = 0 ] || exit 4
# Binary paths: cargo prints them relative or absolute depending on the target dir; take the newest matching file in the target dir instead.
BENCH=$(ls -t $CARGO_TARGET_DIR/release/deps/search-* | grep -v '\.d$' | head -1)
COUNTERS=$(ls -t $CARGO_TARGET_DIR/release/deps/search_counters-* | grep -v '\.d$' | head -1)
ADAPTER=$CARGO_TARGET_DIR/release/adapter-persia
for b in "$BENCH" "$COUNTERS" "$ADAPTER"; do [ -x "$b" ] && [ "$b" -nt $O/after.stamp ] || { echo "missing or stale binary $b"; exit 2; }; done
echo "binaries: $BENCH $COUNTERS $ADAPTER"
cp $BENCH $T/bin/search-head && cp $ADAPTER $T/bin/adapter-persia-head && cp $COUNTERS $T/bin/counters-head || { echo "copy failed"; exit 3; }
(cd $T/bin && sha256sum search-head adapter-persia-head counters-head) > $O/binaries-head.sha256
echo "builds done $(date -Is)"; cat $O/binaries-head.sha256
IDX=$P/data/work/profile-persia-t33-after; Q=$P/data/msmarco/200k/queries-1.jsonl
echo "index $(du -sb $IDX)"
for i in 1 2; do
  $T/machine-state.sh "before counters head r$i"
  PERSIA_PROFILE_INDEX=$IDX/bench.persia PERSIA_PROFILE_QUERIES=$Q $T/bin/counters-head --ignored --nocapture --exact counters_on_the_200k_index > $O/counters-head-r$i.txt 2>&1; echo "counters head r$i exit $? $(date -Is)"
done
n=0; while [ $n -lt 30 ]; do l=$(cut -d' ' -f1 /proc/loadavg); if [ "$(echo "$l < 1.0" | bc)" = 1 ]; then break; fi; sleep 10; n=$((n+1)); done
$T/machine-state.sh "before criterion against t38-before"
cd $T && CRITERION_HOME=$T/criterion $T/bin/search-head --bench --baseline t38-before 'search_single_term_split|search_fixed_cost/term/current/execute|search_top10/|search_relaxed/' > $O/criterion-after.log 2>&1; echo "criterion after exit $? $(date -Is)"
$T/machine-state.sh "after criterion against t38-before"
$T/perf-from.sh base 1 $T/bin/adapter-persia-head 5364 42
$T/perf-from.sh base 2 $T/bin/adapter-persia-head 5364 42
$T/machine-state.sh "after chain done"
echo "after done $(date -Is)"
for r in 1 2; do PASSES=50000 $T/perf-from.sh d96ded1 $r $T/bin/adapter-persia-head 5364 42; done
$T/machine-state.sh "after context records done"
echo "after context done $(date -Is)"
