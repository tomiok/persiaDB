#!/bin/sh
# 15.2.56, the hit/miss split of BlockCache::get_item: every binary of the three sides, built before anything is
# timed.
#   old   196c6b1  the code before #169 (the leaves' [T] compare against it): final57's binaries, checked by
#                  SHA-256; an adapter with every function aligned is built here (worktree t49-base)
#   main  7c24d48  origin/main (#169, #170, #171): worktree t57-main, target seeded forward from 19ed142's; the
#                  aligned target seeded from the aligned build of 6eafc17 (the same crates/ tree as 7c24d48)
#   head  <sha7>   this branch: the main checkout (adapters, CLI, benches) and worktree t49-head (the driver)
# (The harness binary `compare` does not depend on the engine: a side whose harness sources did not change keeps it.)
# A stamp is made once per session (final58/stamp-*): a rerun after a stop keeps it, so "rebuilt" means built in this
# session, after the stamp.
# Usage: build-final58.sh <head sha7>
set -u
T=/tmp/persia-wave8/t49; B=$T/bin; O=$T/final58; CG=/tmp/persia-wave8/cg; H=${1:?head sha7}
R=/home/tomasito/dev/persia; W=/home/tomasito/dev/persia-wt; AL="-C llvm-args=-align-all-functions=6"
fail() { echo "STOP: $*"; exit 1; }
mkdir -p $O/bin/old $O/bin/main $O/bin/head; echo $H > $O/head.sha7
[ "$(git -C $R rev-parse --short=7 HEAD)" = $H ] || fail "head is $(git -C $R rev-parse HEAD)"
[ -z "$(git -C $R status --porcelain --untracked-files=no)" ] || fail "head tree dirty"
[ "$(git -C $W/t49-base rev-parse --short=7 HEAD)" = 196c6b1 ] || fail "old worktree"
[ -z "$(git -C $W/t49-base status --porcelain --untracked-files=no)" ] || fail "old worktree dirty"
bench_exe() { jq -r "select(.reason == \"compiler-artifact\" and .target.name == \"read_only\" and (.target.kind | index(\"bench\"))) | .executable" $1 | tail -1; }
echo "== old $(date -Is)"
(cd $T/final57/bin && grep ' old/' $T/final57/SHA256SUMS | sha256sum -c --quiet) || fail "old binaries changed"
cp $T/final57/bin/old/* $O/bin/old/
cmp -s $B/first_pass-base $O/bin/old/first_pass || fail "first_pass-base is not old's"
cmp -s $B/first_pass-abase $O/bin/old/first_pass-aligned || fail "first_pass-abase is not old's"
[ -e $O/stamp-old ] || touch $O/stamp-old
(cd $W/t49-base && RUSTFLAGS="$AL" CARGO_TARGET_DIR=$T/target-align-base $CG cargo build --release --manifest-path benches/compare/Cargo.toml -p adapter-persia) > $O/build-old-adapter-aligned.log 2>&1 || fail "old aligned adapter"
[ $T/target-align-base/release/adapter-persia -nt $O/stamp-old ] || fail "old aligned adapter not built"
cp $T/target-align-base/release/adapter-persia $O/bin/old/adapter-persia-aligned
echo "== main $(date -Is)"
rm -f $W/t57-main/crates/persia/examples/first_pass.rs
git -C $W/t57-main checkout -q --detach 7c24d48 || fail "checkout main"
[ "$(git -C $W/t57-main rev-parse --short=7 HEAD)" = 7c24d48 ] || fail "main worktree"
[ -z "$(git -C $W/t57-main status --porcelain --untracked-files=no)" ] || fail "main worktree dirty"
cp $T/scripts/first_pass.rs $W/t57-main/crates/persia/examples/first_pass.rs
[ -d $T/target-align-main ] || cp -a $T/target-align-head $T/target-align-main
[ -e $O/stamp-main ] || touch $O/stamp-main
(cd $W/t57-main && CARGO_TARGET_DIR=$T/target-main $CG cargo build --release -p persia-cli) > $O/build-main-cli.log 2>&1 || fail "main cli"
(cd $W/t57-main && CARGO_TARGET_DIR=$T/target-main $CG cargo build --release --manifest-path benches/compare/Cargo.toml --workspace) > $O/build-main-compare.log 2>&1 || fail "main compare"
(cd $W/t57-main && CARGO_TARGET_DIR=$T/target-main $CG cargo bench -p persia-engine --no-run --message-format=json --bench read_only) > $O/build-main-bench.json 2> $O/build-main-bench.log || fail "main bench"
(cd $W/t57-main && CARGO_TARGET_DIR=$T/target-main $CG cargo build --release -p persia --example first_pass) > $O/build-main-driver.log 2>&1 || fail "main driver"
(cd $W/t57-main && RUSTFLAGS="$AL" CARGO_TARGET_DIR=$T/target-align-main $CG cargo build --release -p persia --example first_pass) > $O/build-main-driver-aligned.log 2>&1 || fail "main aligned driver"
(cd $W/t57-main && RUSTFLAGS="$AL" CARGO_TARGET_DIR=$T/target-align-main $CG cargo build --release --manifest-path benches/compare/Cargo.toml -p adapter-persia) > $O/build-main-adapter-aligned.log 2>&1 || fail "main aligned adapter"
M=$T/target-main/release
for f in $M/adapter-persia $M/persia $M/examples/first_pass $T/target-align-main/release/examples/first_pass $T/target-align-main/release/adapter-persia; do [ $f -nt $O/stamp-main ] || fail "main: $f not rebuilt"; done
cp $M/persia $M/compare $M/adapter-persia $M/adapter-tantivy $O/bin/main/
cp "$(bench_exe $O/build-main-bench.json)" $O/bin/main/read_only
cp $M/examples/first_pass $O/bin/main/first_pass
cp $T/target-align-main/release/examples/first_pass $O/bin/main/first_pass-aligned
cp $T/target-align-main/release/adapter-persia $O/bin/main/adapter-persia-aligned
echo "== head $(date -Is)"
[ -e $O/stamp-head ] || touch $O/stamp-head
(cd $R && $CG cargo build --release -p persia-cli) > $O/build-head-cli.log 2>&1 || fail "head cli"
(cd $R && $CG cargo build --release --manifest-path benches/compare/Cargo.toml --workspace) > $O/build-head-compare.log 2>&1 || fail "head compare"
(cd $R && $CG cargo bench -p persia-engine --no-run --message-format=json --bench read_only) > $O/build-head-bench.json 2> $O/build-head-bench.log || fail "head bench"
(cd $R && RUSTFLAGS="$AL" CARGO_TARGET_DIR=$T/target-align-head $CG cargo bench -p persia-engine --no-run --message-format=json --bench read_only) > $O/build-head-bench-aligned.json 2> $O/build-head-bench-aligned.log || fail "head aligned bench"
(cd $R && RUSTFLAGS="$AL" CARGO_TARGET_DIR=$T/target-align-head $CG cargo build --release --manifest-path benches/compare/Cargo.toml -p adapter-persia) > $O/build-head-adapter-aligned.log 2>&1 || fail "head aligned adapter"
HH=$R/benches/compare/target/release
for f in $HH/adapter-persia $R/target/release/persia $T/target-align-head/release/adapter-persia; do [ $f -nt $O/stamp-head ] || fail "head: $f not rebuilt"; done
cp $R/target/release/persia $HH/compare $HH/adapter-persia $HH/adapter-tantivy $O/bin/head/
cp "$(bench_exe $O/build-head-bench.json)" $O/bin/head/read_only
cp "$(bench_exe $O/build-head-bench-aligned.json)" $O/bin/head/read_only-aligned
cp $T/target-align-head/release/adapter-persia $O/bin/head/adapter-persia-aligned
$T/scripts/build-head49.sh $H > $O/build-head-driver.log 2>&1 || fail "head driver"
(cd $W/t49-head && RUSTFLAGS="$AL" CARGO_TARGET_DIR=$T/target-align-head $CG cargo build --release -p persia --example first_pass) > $O/build-head-driver-aligned.log 2>&1 || fail "head aligned driver"
[ $T/target-align-head/release/examples/first_pass -nt $O/stamp-head ] || fail "head aligned driver not rebuilt"
cp $B/first_pass-head $O/bin/head/first_pass
cp $T/target-align-head/release/examples/first_pass $O/bin/head/first_pass-aligned
# The names run49.sh and sorted49.sh read: base and abase are old's (checked above).
cp $O/bin/head/first_pass-aligned $B/first_pass-ahead5
cp $O/bin/main/first_pass $B/first_pass-main
cp $O/bin/main/first_pass-aligned $B/first_pass-amain
for b in adapter-persia adapter-persia-aligned read_only first_pass first_pass-aligned persia; do for s in old main head; do for t in old main head; do
  [ $s = $t ] || { cmp -s $O/bin/$s/$b $O/bin/$t/$b && fail "$s and $t have the same $b"; }; done; done; done
(cd $O/bin && sha256sum old/* main/* head/*) | tee $O/SHA256SUMS
echo "BUILD OK $(date -Is)"
