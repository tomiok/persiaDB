#!/bin/sh
# 15.2.43 phase 2: the cold_open driver at the base 9c0dfa1 (worktree t43-head) and at the head (worktree t43-impl,
# the commit given), each an untracked example built in its own target directory. Usage: build-ab.sh <head sha>
set -u
T=/tmp/persia-wave8/t43; CG=/tmp/persia-wave8/cg; W=/home/tomasito/dev/persia-wt; H=${1:?head sha}
fail() { echo "STOP: $*"; exit 1; }
[ "$(git -C $W/t43-head rev-parse --short=7 HEAD)" = 9c0dfa1 ] || fail "base not 9c0dfa1"
git -C $W/t43-impl checkout -q --detach $H || fail "checkout $H"
[ -z "$(git -C $W/t43-impl status --porcelain --untracked-files=no)" ] || fail "impl dirty"
for side in head impl; do cp $T/scripts/cold_open43.rs $W/t43-$side/crates/persia/examples/cold_open.rs; done
git -C $W/t43-impl rev-parse HEAD > $T/build/impl.head
touch $T/build/ab.stamp
(cd $W/t43-head && CARGO_TARGET_DIR=$T/target-base $CG cargo build --release -p persia --example cold_open) > $T/build/base.log 2>&1 || fail "base build"
(cd $W/t43-impl && CARGO_TARGET_DIR=$T/target-impl $CG cargo build --release -p persia --example cold_open) > $T/build/impl.log 2>&1 || fail "impl build"
for x in base impl; do
  b=$T/target-$x/release/examples/cold_open
  [ -x $b ] && [ $b -nt $T/build/ab.stamp ] || fail "missing or stale $b"
  cp $b $T/bin/cold_open-$x
done
cmp -s $T/bin/cold_open-base $T/bin/cold_open-impl && fail "same binary"
(cd $T/bin && sha256sum cold_open-base cold_open-impl pcache) | tee $T/build/binaries-ab.sha256
echo BUILD OK
