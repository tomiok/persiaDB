#!/bin/sh
# 15.2.56, its first step (cycles by line; measurement only, no engine change): every binary of the two sides,
# built before anything is timed. Each side has two builds of the adapter (benches/compare, adapter-persia, built
# for its package alone as §9.10's aligned adapters were) and two of the driver (first_pass, an untracked example
# of persia), all with every function the build compiles aligned (-C llvm-args=-align-all-functions=6; the
# prebuilt standard library's own functions keep their alignment). Run once; each copy into final61/bin is compared
# with its source (since the review of #173; SHA256SUMS was checked before every session and after the last):
#   aligned  the build of §9.10, where the head's adapter took 14 % more cycles than old's
#   afp      the same with frame pointers (-C force-frame-pointers=yes); the driver's with line tables too
#            (CARGO_PROFILE_RELEASE_DEBUG=line-tables-only; the compare workspace's release profile has them)
#   old   196c6b1  the code before #169: worktree t49-base. Its aligned adapter and aligned driver are §9.10's
#                  (final58/bin/old), checked by SHA-256 and copied; its afp binaries are built here.
#   head  4f00e71  origin/main after #172: the main checkout (the adapters) and worktree t49-head (the drivers),
#                  the aligned ones in the target directory of §9.10's head (afd3eba, an older tree: seeded forward).
# A stamp is made once per session (final61/stamp-*): a rerun after a stop keeps it, so "rebuilt" means built in
# this session, after the stamp.
# Usage: systemd-inhibit --what=idle:sleep build61.sh <head sha7>
# Corrected after its runs, from the review of #173 (2026-12-08): every copy is checked with cmp; SHA256SUMS is
# written with its status checked (no tee), of the eight binaries by name (old/ and head/ now hold shuf61.sh's -alone),
# then printed and its 8 lines checked. The committed outputs are unchanged (the same eight sums, in the same order).
# Corrected again, from the second review of #173 (2026-12-09): a negative check ("cmp -s A B && fail": the two
# must differ) passed when a file was missing (cmp exits 2); same() stops then. The committed outputs are unchanged.
set -u
T=/tmp/persia-wave8/t49; O=$T/final61; CG=/tmp/persia-wave8/cg; H=${1:?head sha7}
R=/home/tomasito/dev/persia; W=/home/tomasito/dev/persia-wt
AL="-C llvm-args=-align-all-functions=6"; FP="-C force-frame-pointers=yes"
fail() { echo "STOP: $*"; exit 1; }
same() { cmp -s "$1" "$2"; case $? in 0) return 0;; 1) return 1;; *) fail "cannot compare $1 with $2";; esac; }  # a missing file stops it
mkdir -p $O/bin/old $O/bin/head; echo $H > $O/head.sha7
[ "$(git -C $R rev-parse --short=7 HEAD)" = $H ] || fail "head is $(git -C $R rev-parse HEAD)"
[ "$(git -C $R rev-parse HEAD)" = "$(git -C $R rev-parse origin/main)" ] || fail "head is not origin/main"
[ -z "$(git -C $R status --porcelain --untracked-files=no)" ] || fail "head tree dirty"
[ "$(git -C $W/t49-base rev-parse --short=7 HEAD)" = 196c6b1 ] || fail "old worktree"
[ -z "$(git -C $W/t49-base status --porcelain --untracked-files=no)" ] || fail "old worktree dirty"
cmp -s $T/scripts/first_pass.rs $W/t49-base/crates/persia/examples/first_pass.rs || fail "old's driver source"
echo "== old $(date -Is)"
(cd $T/final58/bin && grep -E ' old/(adapter-persia-aligned|first_pass-aligned)$' $T/final58/SHA256SUMS | sha256sum -c --quiet) || fail "old aligned binaries changed"
for b in adapter-persia-aligned first_pass-aligned; do
  cp $T/final58/bin/old/$b $O/bin/old/$b && cmp -s $T/final58/bin/old/$b $O/bin/old/$b || fail "copy old $b"; done
[ -e $O/stamp-old ] || touch $O/stamp-old
(cd $W/t49-base && RUSTFLAGS="$AL $FP" CARGO_TARGET_DIR=$T/target-afp-base $CG cargo build --release --manifest-path benches/compare/Cargo.toml -p adapter-persia) > $O/build-old-adapter-afp.log 2>&1 || fail "old afp adapter"
(cd $W/t49-base && RUSTFLAGS="$AL $FP" CARGO_PROFILE_RELEASE_DEBUG=line-tables-only CARGO_TARGET_DIR=$T/target-afp-base $CG cargo build --release -p persia --example first_pass) > $O/build-old-driver-afp.log 2>&1 || fail "old afp driver"
for f in $T/target-afp-base/release/adapter-persia $T/target-afp-base/release/examples/first_pass; do [ $f -nt $O/stamp-old ] || fail "old: $f not built"; done
cp $T/target-afp-base/release/adapter-persia $O/bin/old/adapter-persia-afp && cmp -s $T/target-afp-base/release/adapter-persia $O/bin/old/adapter-persia-afp || fail "copy $O/bin/old/adapter-persia-afp"
cp $T/target-afp-base/release/examples/first_pass $O/bin/old/first_pass-afp && cmp -s $T/target-afp-base/release/examples/first_pass $O/bin/old/first_pass-afp || fail "copy $O/bin/old/first_pass-afp"
echo "== head $(date -Is)"
rm -f $W/t49-head/crates/persia/examples/first_pass.rs
git -C $W/t49-head checkout -q --detach $H || fail "checkout head"
[ "$(git -C $W/t49-head rev-parse HEAD)" = "$(git -C $R rev-parse HEAD)" ] || fail "head worktree"
[ -z "$(git -C $W/t49-head status --porcelain --untracked-files=no)" ] || fail "head worktree dirty"
cp $T/scripts/first_pass.rs $W/t49-head/crates/persia/examples/first_pass.rs
[ -e $O/stamp-head ] || touch $O/stamp-head
(cd $R && RUSTFLAGS="$AL" CARGO_TARGET_DIR=$T/target-align-head $CG cargo build --release --manifest-path benches/compare/Cargo.toml -p adapter-persia) > $O/build-head-adapter-aligned.log 2>&1 || fail "head aligned adapter"
(cd $W/t49-head && RUSTFLAGS="$AL" CARGO_TARGET_DIR=$T/target-align-head $CG cargo build --release -p persia --example first_pass) > $O/build-head-driver-aligned.log 2>&1 || fail "head aligned driver"
(cd $R && RUSTFLAGS="$AL $FP" CARGO_TARGET_DIR=$T/target-afp-head $CG cargo build --release --manifest-path benches/compare/Cargo.toml -p adapter-persia) > $O/build-head-adapter-afp.log 2>&1 || fail "head afp adapter"
(cd $W/t49-head && RUSTFLAGS="$AL $FP" CARGO_PROFILE_RELEASE_DEBUG=line-tables-only CARGO_TARGET_DIR=$T/target-afp-head $CG cargo build --release -p persia --example first_pass) > $O/build-head-driver-afp.log 2>&1 || fail "head afp driver"
for f in $T/target-align-head/release/adapter-persia $T/target-align-head/release/examples/first_pass $T/target-afp-head/release/adapter-persia $T/target-afp-head/release/examples/first_pass; do [ $f -nt $O/stamp-head ] || fail "head: $f not rebuilt"; done
[ -z "$(git -C $R status --porcelain --untracked-files=no)" ] || fail "head tree changed during the build"
cp $T/target-align-head/release/adapter-persia $O/bin/head/adapter-persia-aligned && cmp -s $T/target-align-head/release/adapter-persia $O/bin/head/adapter-persia-aligned || fail "copy $O/bin/head/adapter-persia-aligned"
cp $T/target-align-head/release/examples/first_pass $O/bin/head/first_pass-aligned && cmp -s $T/target-align-head/release/examples/first_pass $O/bin/head/first_pass-aligned || fail "copy $O/bin/head/first_pass-aligned"
cp $T/target-afp-head/release/adapter-persia $O/bin/head/adapter-persia-afp && cmp -s $T/target-afp-head/release/adapter-persia $O/bin/head/adapter-persia-afp || fail "copy $O/bin/head/adapter-persia-afp"
cp $T/target-afp-head/release/examples/first_pass $O/bin/head/first_pass-afp && cmp -s $T/target-afp-head/release/examples/first_pass $O/bin/head/first_pass-afp || fail "copy $O/bin/head/first_pass-afp"
for b in adapter-persia-aligned adapter-persia-afp first_pass-aligned first_pass-afp; do
  same $O/bin/old/$b $O/bin/head/$b && fail "old and head have the same $b"; done
(cd $O/bin && sha256sum old/adapter-persia-afp old/adapter-persia-aligned old/first_pass-afp old/first_pass-aligned \
  head/adapter-persia-afp head/adapter-persia-aligned head/first_pass-afp head/first_pass-aligned) > $O/SHA256SUMS || fail sums
cat $O/SHA256SUMS; [ "$(wc -l < $O/SHA256SUMS)" = 8 ] || fail "SHA256SUMS: $(wc -l < $O/SHA256SUMS) lines, not 8"
echo "BUILD OK $(date -Is)"
