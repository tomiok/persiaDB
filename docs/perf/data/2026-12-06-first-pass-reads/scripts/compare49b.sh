#!/bin/sh
# 15.2.49: two compare runs at the head $HEAD7 and two at the base 196c6b1 (origin/main, #168)
# alternating head, base, head, base (eligible protocol: no --allow-noisy, 5 reps, pinned data),
# each in its own --results directory. Derived from 15.2.43's compare43.sh by replacing the tags, then the paths. All
# builds first (one cargo job at a time; head in the main checkout with benches/compare's own target dir, base in its
# worktree with its own); each build's exit status and each binary's freshness are checked before anything runs. Then
# nothing but the harness runs, and no tracked file changes.
set -u
HEAD7=${1:?usage: compare49.sh <head sha7>}
R=/home/tomasito/dev/persia; W=/home/tomasito/dev/persia-wt/t49-base; T=/tmp/persia-wave8/t49; O=$T/compare2; CG=/tmp/persia-wave8/cg
P=/home/tomasito/dev/persia-wt/perf-batch1/benches/compare
fail() { echo "STOP: $*"; exit 1; }
mkdir -p $O; [ -e $O/compare.stamp ] || touch $O/compare.stamp  # 15.2.49b: kept from a first attempt that stopped before any run
cd $R || fail "no $R"
[ -z "$(git status --porcelain --untracked-files=no)" ] || fail "head tree dirty: $(git status --porcelain --untracked-files=no)"
[ "$(git rev-parse --short=7 HEAD)" = $HEAD7 ] || fail "head is $(git rev-parse HEAD)"
echo "compare start $(date -Is) head $(git rev-parse HEAD)"
$CG cargo build --release -p persia-cli > $O/build-cli-compare.log 2>&1 || fail "head cli build"
$CG cargo build --release --manifest-path benches/compare/Cargo.toml --workspace > $O/build-compare.log 2>&1 || fail "head compare build"
H=$R/benches/compare/target/release
for b in $R/target/release/persia $H/compare $H/adapter-persia $H/adapter-tantivy; do [ -x $b ] || fail "missing $b"; done
[ $H/adapter-persia -nt $O/compare.stamp ] || fail "head adapter-persia not rebuilt"
sha256sum $R/target/release/persia $H/compare $H/adapter-persia $H/adapter-tantivy > $O/binaries-compare.sha256
git status --porcelain > $O/compare-status.txt; echo "git_sha $(git rev-parse HEAD)" >> $O/compare-status.txt
echo "head builds done $(date -Is)"
cd $W || fail "no $W"
[ "$(git rev-parse --short=7 HEAD)" = 196c6b1 ] || fail "base is $(git rev-parse HEAD)"
[ -z "$(git status --porcelain --untracked-files=no)" ] || fail "base tree dirty: $(git status --porcelain --untracked-files=no)"
B=$T/target-base/release
CARGO_TARGET_DIR=$T/target-base $CG cargo build --release -p persia-cli > $O/build-cli-compare-base.log 2>&1 || fail "base cli build"
CARGO_TARGET_DIR=$T/target-base $CG cargo build --release --manifest-path benches/compare/Cargo.toml --workspace > $O/build-compare-base.log 2>&1 || fail "base compare build"
for b in $B/persia $B/compare $B/adapter-persia $B/adapter-tantivy; do [ -x $b ] || fail "missing $b"; done
# 15.2.49b: the base is unchanged since compare49.sh, so cargo relinks nothing: its binaries must be the first runs'.
sha256sum $B/persia $B/compare $B/adapter-persia $B/adapter-tantivy | cmp -s - $T/compare/binaries-compare-base.sha256 || fail "base binaries differ from the first runs"
sha256sum $B/persia $B/compare $B/adapter-persia $B/adapter-tantivy > $O/binaries-compare-base.sha256
cmp -s $B/adapter-persia $H/adapter-persia && fail "base and head adapter-persia are the same binary"
echo "base builds done $(date -Is)"; cat $O/binaries-compare.sha256 $O/binaries-compare-base.sha256
for i in 1 2; do
  RES=$P/results-15.2.49b-run$i; [ -e $RES ] && fail "$RES exists"; mkdir -p $RES
  $T/scripts/state49.sh "before compare run $i at head" || fail state
  cd $R/benches/compare && $H/compare run --tier 200k --engines persia,tantivy --data $P/data/msmarco --work $P/data/work --results $RES --quiet-wait 1800 --persia-cli $R/target/release/persia > $O/compare-run-$i.log 2>&1
  echo "compare run $i exit $? $(date -Is)"
  $T/scripts/state49.sh "after compare run $i at head" || fail state
  ls $RES/*.json | sed 's#.*/##' | sort | tee $O/compare-run-$i.id
  RES=$P/results-15.2.49b-base-run$i; [ -e $RES ] && fail "$RES exists"; mkdir -p $RES
  $T/scripts/state49.sh "before compare base run $i" || fail state
  cd $W/benches/compare && $B/compare run --tier 200k --engines persia,tantivy --data $P/data/msmarco --work $P/data/work --results $RES --quiet-wait 1800 --persia-cli $B/persia > $O/compare-base-run-$i.log 2>&1
  echo "compare base run $i exit $? $(date -Is)"
  $T/scripts/state49.sh "after compare base run $i" || fail state
  ls $RES/*.json | sed 's#.*/##' | sort | tee $O/compare-base-run-$i.id
done
cd $R && git status --porcelain > $O/compare-status-after.txt
echo "compare done $(date -Is)"
