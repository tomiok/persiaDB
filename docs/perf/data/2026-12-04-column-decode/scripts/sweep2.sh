#!/bin/sh
# t40 sweep 2 (context, scratch build: 9702683 + 15.2.15 work in progress (density rule) + sweep2.patch, the rule's
# numbers from PERSIA_T40_SAMPLE / _GAP / _CAP): builds the adapter and the segment bench in target-sweep, then per
# configuration, twice (forward, then reverse): the warm profile of `sorted` and `facet` (20 passes after 1 warm-up)
# and the segment_columns benches (dense and sparse, --save-baseline s2-<label>-r<run>).
set -u
T=/tmp/persia-wave8/t40; O=$T/out/sweep2; CG=/tmp/persia-wave8/cg; W=/home/tomasito/dev/persia-wt/t40-sweep
P=/home/tomasito/dev/persia-wt/perf-batch1/benches/compare
IDX=$P/data/work/profile-persia-t33-after; Q=$P/data/msmarco/200k/queries-1.jsonl
fail() { echo "STOP: $*"; exit 1; }
mkdir -p $O; touch $O/build.stamp
git -C $W diff | cmp -s - $T/scripts/sweep2.patch || fail "sweep worktree diff is not sweep2.patch"
cd $W && CARGO_TARGET_DIR=$T/target-sweep $CG cargo build --release --manifest-path benches/compare/Cargo.toml -p adapter-persia > $O/build-adapter.log 2>&1 || fail "adapter build"
cd $W && CARGO_TARGET_DIR=$T/target-sweep $CG cargo bench -p persia-engine --bench segment --no-run > $O/build-bench.log 2>&1 || fail "bench build"
A=$T/target-sweep/release/adapter-persia; S=$(ls -t $T/target-sweep/release/deps/segment-* | grep -v '\.d$' | head -1)
for b in $A $S; do [ -x $b ] && [ $b -nt $O/build.stamp ] || fail "stale $b"; done
cp $A $T/bin/adapter-persia-sweep2; cp $S $T/bin/bench-segment-sweep2; (cd $T/bin && sha256sum adapter-persia-sweep2 bench-segment-sweep2) | tee $O/binaries.sha256
echo "sweep2 builds done $(date -Is)"
CONFIGS="control:0:0:0 flat64:1025:0:64 s8g4c256:8:4:256 s8g2c256:8:2:256 s8g8c256:8:8:256 s4g4c256:4:4:256 s16g4c256:16:4:256 s8g4off:8:4:1025"
REV=$(echo $CONFIGS | tr ' ' '\n' | tac | tr '\n' ' ')
for run in 1 2; do
  case $run in 1) list=$CONFIGS;; 2) list=$REV;; esac
  for c in $list; do
    label=${c%%:*}; rest=${c#*:}; s=${rest%%:*}; rest=${rest#*:}; g=${rest%%:*}; cap=${rest#*:}
    for row in sorted facet; do
      [ "$(du -sb $IDX | cut -f1)" = 84250720 ] || fail "index shape changed"
      n=$row-$label-r$run; $T/machine-state.sh "before sweep2 $n" > /dev/null
      PERSIA_T40_SAMPLE=$s PERSIA_T40_GAP=$g PERSIA_T40_CAP=$cap $T/bin/adapter-persia-sweep2 profile --dir $IDX --queries $Q --kinds $row --passes 20 --warmup-passes 1 > $O/$n.json 2> $O/$n.err; st=$?
      $T/machine-state.sh "after sweep2 $n exit $st" > /dev/null; [ $st = 0 ] || fail "$n"
      echo "$n $(jq -c '.rows[] .latency | [.p50_ms, .p99_ms, .mean_ms]' $O/$n.json)"
    done
    $T/machine-state.sh "before sweep2 bench $label r$run" > /dev/null
    cd $T && PERSIA_T40_SAMPLE=$s PERSIA_T40_GAP=$g PERSIA_T40_CAP=$cap CRITERION_HOME=$T/criterion-sweep2 $T/bin/bench-segment-sweep2 --bench --save-baseline s2-$label-r$run '^segment_columns' > $O/bench-$label-r$run.log 2>&1; st=$?
    $T/machine-state.sh "after sweep2 bench $label r$run exit $st" > /dev/null; [ $st = 0 ] || fail "bench $label r$run"
    echo "bench $label r$run done $(date -Is)"
  done
done
echo "sweep2 done $(date -Is)"
