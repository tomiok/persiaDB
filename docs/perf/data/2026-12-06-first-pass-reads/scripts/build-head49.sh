#!/bin/sh
# 15.2.49 phase 2: the first_pass driver at the head (worktree t49-head, checked out at the commit given), an
# untracked example of persia, in its own target directory (seeded forward from the base's), and a frame-pointer
# build of it. The base's binaries are build49.sh's. Usage: build-head49.sh <sha> [fp]
set -u
T=/tmp/persia-wave8/t49; CG=/tmp/persia-wave8/cg; W=/home/tomasito/dev/persia-wt; H=${1:?head sha}; FP=${2:-}
fail() { echo "STOP: $*"; exit 1; }
rm -f $W/t49-head/crates/persia/examples/first_pass.rs
git -C $W/t49-head checkout -q --detach $H || fail "checkout $H"
[ -z "$(git -C $W/t49-head status --porcelain --untracked-files=no)" ] || fail "head dirty"
cp $T/scripts/first_pass.rs $W/t49-head/crates/persia/examples/first_pass.rs
git -C $W/t49-head rev-parse HEAD > $T/build/head.head
touch $T/build/stamp-head
(cd $W/t49-head && CARGO_TARGET_DIR=$T/target-head $CG cargo build --release -p persia --example first_pass) > $T/build/head.log 2>&1 || fail "head build"
b=$T/target-head/release/examples/first_pass
[ -x $b ] && [ $b -nt $T/build/stamp-head ] || fail "missing or stale $b"
cp $b $T/bin/first_pass-head
if [ "$FP" = fp ]; then
  (cd $W/t49-head && CARGO_TARGET_DIR=$T/target-fp-head RUSTFLAGS="-C force-frame-pointers=yes" CARGO_PROFILE_RELEASE_DEBUG=line-tables-only $CG cargo build --release -p persia --example first_pass) > $T/build/fp-head.log 2>&1 || fail "fp head build"
  cp $T/target-fp-head/release/examples/first_pass $T/bin/first_pass-fp-head
fi
cmp -s $T/bin/first_pass-base $T/bin/first_pass-head && fail "same binary as the base"
(cd $T/bin && sha256sum first_pass-base first_pass-head) | tee $T/build/binaries-head.sha256
echo BUILD OK
