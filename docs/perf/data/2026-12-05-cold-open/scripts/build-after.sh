#!/bin/sh
# t12/t13: the cold_open driver at the 15.2.13 head (9087ed3; clean + untracked example) and its instrumented copy.
set -u
T=/tmp/persia-wave8/t12; O=$T/out; CG=/tmp/persia-wave8/cg; W=/home/tomasito/dev/persia-wt
fail() { echo "STOP: $*"; exit 1; }
touch $O/build-after.stamp
for side in after instr; do
  git -C $W/t13-$side rev-parse HEAD > $O/build-13$side.head
  git -C $W/t13-$side status --porcelain > $O/build-13$side.status
  git -C $W/t13-$side diff > $O/build-13$side.diff
done
(cd $W/t13-after && CARGO_TARGET_DIR=$T/target-after $CG cargo build --release -p persia --example cold_open) > $O/build-13after.log 2>&1 || fail "after build"
(cd $W/t13-instr && CARGO_TARGET_DIR=$T/target-after-instr $CG cargo build --release -p persia --example cold_open) > $O/build-13instr.log 2>&1 || fail "instr build"
for x in after after-instr; do
  b=$T/target-$x/release/examples/cold_open
  [ -x $b ] && [ $b -nt $O/build-after.stamp ] || fail "missing or stale $b"
  cp $b $T/bin/cold_open-$x || fail copy
done
cmp -s $T/bin/cold_open-after $T/bin/cold_open-head && fail "after and head binaries identical"
(cd $T/bin && sha256sum cold_open-after cold_open-after-instr) | tee $O/binaries-cold-open-after.sha256
echo BUILD OK
