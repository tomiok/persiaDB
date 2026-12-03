#!/bin/sh
# 15.2.35: two compare runs at the branch head (eligible protocol: no --allow-noisy, 5 reps, pinned data), each with
# its own --results directory. Builds first (one cargo job at a time), then nothing but the harness runs.
set -u
R=/home/tomasito/dev/persia; T=/tmp/persia-wave8/t35; O=$T/out; CG=/tmp/persia-wave8/cg
P=/home/tomasito/dev/persia-wt/perf-batch1/benches/compare
n=${1:-2}
cd $R || exit 1
echo "compare start $(date -Is) head $(git rev-parse HEAD) dirty $(git status --porcelain --untracked-files=no | wc -l)"
$CG cargo build --release -p persia-cli > $O/build-cli-compare.log 2>&1; echo "cli build exit $? $(date -Is)"
$CG cargo build --release --manifest-path benches/compare/Cargo.toml --workspace > $O/build-compare.log 2>&1; echo "compare build exit $? $(date -Is)"
sha256sum $R/target/release/persia $R/benches/compare/target/release/compare $R/benches/compare/target/release/adapter-persia $R/benches/compare/target/release/adapter-tantivy > $O/binaries-compare.sha256
git status --porcelain > $O/compare-status.txt; echo "git_sha $(git rev-parse HEAD)" >> $O/compare-status.txt
i=1
while [ $i -le $n ]; do
  RES=$P/results-15.2.35-run$i
  mkdir -p $RES
  $T/machine-state.sh "before compare run $i at head"
  cd $R/benches/compare && ./target/release/compare run --tier 200k --engines persia,tantivy --data $P/data/msmarco --work $P/data/work --results $RES --quiet-wait 1800 > $O/compare-run-$i.log 2>&1
  echo "compare run $i exit $? $(date -Is)"
  cd $R
  $T/machine-state.sh "after compare run $i at head"
  ls $RES/*.json | sed 's#.*/##' | sort | tee $O/compare-run-$i.id
  i=$((i+1))
done
git status --porcelain > $O/compare-status-after.txt
echo "compare done $(date -Is)"
