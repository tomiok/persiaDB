#!/bin/sh
# 15.2.35 context: two compare runs at the base 105750a the same afternoon as the head's two, so the head's rows can be
# read against the day rather than against 15.2.33's rows of the night before. Built in the base worktree with its own
# target dir (one cargo job at a time), its own --results directories; then nothing but the harness runs.
set -u
W=/home/tomasito/dev/persia-wt/t35-base; T=/tmp/persia-wave8/t35; O=$T/out; CG=/tmp/persia-wave8/cg
P=/home/tomasito/dev/persia-wt/perf-batch1/benches/compare
export CARGO_TARGET_DIR=$T/target-base
cd $W || exit 1
echo "compare-base start $(date -Is) head $(git rev-parse HEAD) dirty $(git status --porcelain --untracked-files=no | wc -l)"
$CG cargo build --release -p persia-cli > $O/build-cli-compare-base.log 2>&1; echo "cli build exit $? $(date -Is)"
$CG cargo build --release --manifest-path benches/compare/Cargo.toml --workspace > $O/build-compare-base.log 2>&1; echo "compare build exit $? $(date -Is)"
B=$CARGO_TARGET_DIR/release
sha256sum $B/persia $B/compare $B/adapter-persia $B/adapter-tantivy > $O/binaries-compare-base.sha256
i=1
while [ $i -le 2 ]; do
  RES=$P/results-15.2.35-base-run$i
  mkdir -p $RES
  $T/machine-state.sh "before compare base run $i"
  cd $W/benches/compare && $B/compare run --tier 200k --engines persia,tantivy --data $P/data/msmarco --work $P/data/work --results $RES --quiet-wait 1800 --persia-cli $B/persia > $O/compare-base-run-$i.log 2>&1
  echo "compare base run $i exit $? $(date -Is)"
  cd $W
  $T/machine-state.sh "after compare base run $i"
  ls $RES/*.json | sed 's#.*/##' | sort | tee $O/compare-base-run-$i.id
  i=$((i+1))
done
echo "compare-base done $(date -Is)"
