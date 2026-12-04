#!/bin/sh
# t40 sweep (context, scratch build: 9702683 + 15.2.15 work in progress + sweep.patch, DECODE_AFTER from
# PERSIA_T40_DECODE_AFTER): builds the adapter and the segment bench in target-sweep, then per bound, twice (ascending,
# then descending): the warm profile of `sorted` and `facet` (20 passes after 1 warm-up) and the segment_columns benches
# (dense and sparse, --save-baseline sweep-<bound>-r<run>).
set -u
T=/tmp/persia-wave8/t40; O=$T/out/sweep; CG=/tmp/persia-wave8/cg; W=/home/tomasito/dev/persia-wt/t40-sweep
P=/home/tomasito/dev/persia-wt/perf-batch1/benches/compare
IDX=$P/data/work/profile-persia-t33-after; Q=$P/data/msmarco/200k/queries-1.jsonl
fail() { echo "STOP: $*"; exit 1; }
mkdir -p $O; touch $O/build.stamp
git -C $W diff | cmp -s - $T/scripts/sweep.patch || fail "sweep worktree diff is not sweep.patch"
cd $W && CARGO_TARGET_DIR=$T/target-sweep $CG cargo build --release --manifest-path benches/compare/Cargo.toml -p adapter-persia > $O/build-adapter.log 2>&1 || fail "adapter build"
cd $W && CARGO_TARGET_DIR=$T/target-sweep $CG cargo bench -p persia-engine --bench segment --no-run > $O/build-bench.log 2>&1 || fail "bench build"
A=$T/target-sweep/release/adapter-persia; S=$(ls -t $T/target-sweep/release/deps/segment-* | grep -v '\.d$' | head -1)
for b in $A $S; do [ -x $b ] && [ $b -nt $O/build.stamp ] || fail "stale $b"; done
cp $A $T/bin/adapter-persia-sweep; cp $S $T/bin/bench-segment-sweep; (cd $T/bin && sha256sum adapter-persia-sweep bench-segment-sweep) | tee $O/binaries.sha256
echo "sweep builds done $(date -Is)"
for run in 1 2; do
  case $run in 1) list="0 16 32 64 128 256 1025";; 2) list="1025 256 128 64 32 16 0";; esac
  for t in $list; do
    for row in sorted facet; do
      [ "$(du -sb $IDX | cut -f1)" = 84250720 ] || fail "index shape changed"
      n=$row-t$t-r$run; $T/machine-state.sh "before sweep $n" > /dev/null
      PERSIA_T40_DECODE_AFTER=$t $T/bin/adapter-persia-sweep profile --dir $IDX --queries $Q --kinds $row --passes 20 --warmup-passes 1 > $O/$n.json 2> $O/$n.err; s=$?
      $T/machine-state.sh "after sweep $n exit $s" > /dev/null; [ $s = 0 ] || fail "$n"
      echo "$n p50 $(grep -m1 '"p50_ms"' $O/$n.json | tr -dc '0-9.') p99 $(grep -m1 '"p99_ms"' $O/$n.json | tr -dc '0-9.')"
    done
    $T/machine-state.sh "before sweep bench t$t r$run" > /dev/null
    cd $T && PERSIA_T40_DECODE_AFTER=$t CRITERION_HOME=$T/criterion-sweep $T/bin/bench-segment-sweep --bench --save-baseline sweep-$t-r$run '^segment_columns' > $O/bench-t$t-r$run.log 2>&1; s=$?
    $T/machine-state.sh "after sweep bench t$t r$run exit $s" > /dev/null; [ $s = 0 ] || fail "bench t$t r$run"
    echo "bench t$t r$run done $(date -Is)"
  done
done
echo "sweep done $(date -Is)"
