#!/bin/sh
# t12: build the cold_open example in the head (clean + untracked example) and instrumented worktrees, plus a
# frame-pointer build of the head. Usage: build.sh
set -u
T=/tmp/persia-wave8/t12; O=$T/out; CG=/tmp/persia-wave8/cg; W=/home/tomasito/dev/persia-wt
fail() { echo "STOP: $*"; exit 1; }
mkdir -p $O $T/bin
touch $O/build.stamp
for side in head instr; do
  git -C $W/t12-$side rev-parse HEAD > $O/build-$side.head
  git -C $W/t12-$side status --porcelain > $O/build-$side.status
  git -C $W/t12-$side diff > $O/build-$side.diff
done
(cd $W/t12-head && CARGO_TARGET_DIR=$T/target-head $CG cargo build --release -p persia --example cold_open) > $O/build-head.log 2>&1 || fail "head build"
(cd $W/t12-instr && CARGO_TARGET_DIR=$T/target-instr $CG cargo build --release -p persia --example cold_open) > $O/build-instr.log 2>&1 || fail "instr build"
(cd $W/t12-head && RUSTFLAGS="-C force-frame-pointers=yes" CARGO_TARGET_DIR=$T/target-fp-head $CG cargo build --release -p persia --example cold_open) > $O/build-fp-head.log 2>&1 || fail "fp build"
for x in head instr fp-head; do
  b=$T/target-$x/release/examples/cold_open
  [ -x $b ] && [ $b -nt $O/build.stamp ] || fail "missing or stale $b"
  cp $b $T/bin/cold_open-$x || fail copy
done
cmp -s $T/bin/cold_open-head $T/bin/cold_open-instr && fail "head and instr binaries identical"
(cd $T/bin && sha256sum cold_open-head cold_open-instr cold_open-fp-head) | tee $O/binaries-cold-open.sha256
echo BUILD OK
