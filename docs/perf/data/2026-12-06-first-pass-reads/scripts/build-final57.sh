#!/bin/sh
# 15.2.56, the final A/B: every binary of the three sides, built before anything is timed.
#   old   196c6b1  the code before #169 (the leaves' [T] compare against it): already built, checked by SHA-256
#   main  19ed142  origin/main (#169 squashed, #170): worktree t57-main, target seeded forward from the old base's
#   head  <sha7>   this branch: the main checkout (adapters, CLI, benches) and worktree t49-head (the driver)
# Usage: build-final57.sh <head sha7>
set -u
T=/tmp/persia-wave8/t49; B=$T/bin; O=$T/final57; CG=/tmp/persia-wave8/cg; H=${1:?head sha7}
R=/home/tomasito/dev/persia; W=/home/tomasito/dev/persia-wt
fail() { echo "STOP: $*"; exit 1; }
mkdir -p $O/bin/old $O/bin/main $O/bin/head
[ "$(git -C $R rev-parse --short=7 HEAD)" = $H ] || fail "head is $(git -C $R rev-parse HEAD)"
[ -z "$(git -C $R status --porcelain --untracked-files=no)" ] || fail "head tree dirty"
[ "$(git -C $W/t57-main rev-parse --short=7 HEAD)" = 19ed142 ] || fail "main worktree"
[ -z "$(git -C $W/t57-main status --porcelain --untracked-files=no)" ] || fail "main worktree dirty"
bench_exe() { jq -r "select(.reason == \"compiler-artifact\" and .target.name == \"read_only\" and (.target.kind | index(\"bench\"))) | .executable" $1 | tail -1; }
echo "== old $(date -Is)"
OB=/home/tomasito/dev/persia-wt/t57-data/bin/base
(cd $OB && sha256sum persia compare adapter-persia adapter-tantivy | awk '{print $1}') | cmp -s - $(awk '{print $1}' $T/compare3/binaries-compare-base.sha256 > $O/old.sums; echo $O/old.sums) || fail "old binaries changed"
cp $OB/persia $OB/compare $OB/adapter-persia $OB/adapter-tantivy $O/bin/old/
cp $B/base-read_only $O/bin/old/read_only; cp $B/align-base-read_only $O/bin/old/read_only-aligned
cp $B/first_pass-base $O/bin/old/first_pass; cp $B/first_pass-abase $O/bin/old/first_pass-aligned
echo "== main $(date -Is)"
[ -d $T/target-main ] || cp -a $T/target-base $T/target-main
touch $O/stamp-main
(cd $W/t57-main && CARGO_TARGET_DIR=$T/target-main $CG cargo build --release -p persia-cli) > $O/build-main-cli.log 2>&1 || fail "main cli"
(cd $W/t57-main && CARGO_TARGET_DIR=$T/target-main $CG cargo build --release --manifest-path benches/compare/Cargo.toml --workspace) > $O/build-main-compare.log 2>&1 || fail "main compare"
(cd $W/t57-main && CARGO_TARGET_DIR=$T/target-main $CG cargo bench -p persia-engine --no-run --message-format=json --bench read_only) > $O/build-main-bench.json 2> $O/build-main-bench.log || fail "main bench"
M=$T/target-main/release
[ $M/adapter-persia -nt $O/stamp-main ] || fail "main adapter not rebuilt"
cp $M/persia $M/compare $M/adapter-persia $M/adapter-tantivy $O/bin/main/
cp "$(bench_exe $O/build-main-bench.json)" $O/bin/main/read_only
echo "== head $(date -Is)"
touch $O/stamp-head
(cd $R && $CG cargo build --release -p persia-cli) > $O/build-head-cli.log 2>&1 || fail "head cli"
(cd $R && $CG cargo build --release --manifest-path benches/compare/Cargo.toml --workspace) > $O/build-head-compare.log 2>&1 || fail "head compare"
(cd $R && $CG cargo bench -p persia-engine --no-run --message-format=json --bench read_only) > $O/build-head-bench.json 2> $O/build-head-bench.log || fail "head bench"
(cd $R && RUSTFLAGS="-C llvm-args=-align-all-functions=6" CARGO_TARGET_DIR=$T/target-align-head $CG cargo bench -p persia-engine --no-run --message-format=json --bench read_only) > $O/build-head-bench-aligned.json 2> $O/build-head-bench-aligned.log || fail "head aligned bench"
HH=$R/benches/compare/target/release
[ $HH/adapter-persia -nt $O/stamp-head ] || fail "head adapter not rebuilt"
cp $R/target/release/persia $HH/compare $HH/adapter-persia $HH/adapter-tantivy $O/bin/head/
cp "$(bench_exe $O/build-head-bench.json)" $O/bin/head/read_only
cp "$(bench_exe $O/build-head-bench-aligned.json)" $O/bin/head/read_only-aligned
$T/scripts/build-head49.sh $H > $O/build-head-driver.log 2>&1 || fail "head driver"
(cd $W/t49-head && RUSTFLAGS="-C llvm-args=-align-all-functions=6" CARGO_TARGET_DIR=$T/target-align-head $CG cargo build --release -p persia --example first_pass) > $O/build-head-driver-aligned.log 2>&1 || fail "head aligned driver"
cp $B/first_pass-head $O/bin/head/first_pass
cp $T/target-align-head/release/examples/first_pass $O/bin/head/first_pass-aligned
cp $O/bin/head/first_pass-aligned $B/first_pass-ahead4
for s in old main head; do for b in adapter-persia read_only; do for t in old main head; do [ $s = $t ] || { cmp -s $O/bin/$s/$b $O/bin/$t/$b && fail "$s and $t have the same $b"; }; done; done; done
(cd $O/bin && sha256sum old/* main/* head/*) | tee $O/SHA256SUMS
echo "BUILD OK $(date -Is)"
