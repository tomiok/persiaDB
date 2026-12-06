#!/bin/sh
# 15.2.45 [T]: the cold_open driver at the batch head ($1, worktree w45) and at the base 8ae11ee (worktree w10-base,
# its compare target directory), beside cold_open-head of build45.sh (43680ac0's code: the batch before 15.2.45).
# The example is untracked in both trees. Usage: build45b.sh <head sha>
set -u
H=${1:?head sha}; C=/tmp/persia-wave8/w10/cold; CG=/tmp/persia-wave8/cg
W=/home/tomasito/dev/persia-wt/w45; WB=/home/tomasito/dev/persia-wt/w10-base
fail() { echo "STOP: $*"; exit 1; }
cd $W || fail "no $W"
git checkout -q -- . && git checkout -q --detach $H || fail "checkout $H"
[ -z "$(git status --porcelain --untracked-files=no)" ] || fail "w45 dirty"
cp $C/cold_open.rs crates/persia/examples/cold_open.rs
touch $C/build/impl.stamp; git rev-parse HEAD > $C/build/impl.head
CARGO_TARGET_DIR=/tmp/persia-wave8/w10/target-w45 $CG cargo build --release -p persia --example cold_open > $C/build/impl.log 2>&1 || fail "impl build"
b=/tmp/persia-wave8/w10/target-w45/release/examples/cold_open; [ $b -nt $C/build/impl.stamp ] || fail "stale impl"
cp $b $C/bin/cold_open-impl
cd $WB || fail "no $WB"
[ "$(git rev-parse --short=7 HEAD)" = 8ae11ee ] || fail "base is $(git rev-parse HEAD)"
cp $C/cold_open.rs crates/persia/examples/cold_open.rs
touch $C/build/base.stamp
CARGO_TARGET_DIR=/tmp/persia-wave8/w10/target-base $CG cargo build --release -p persia --example cold_open > $C/build/base.log 2>&1 || fail "base build"
b=/tmp/persia-wave8/w10/target-base/release/examples/cold_open; [ $b -nt $C/build/base.stamp ] || fail "stale base"
cp $b $C/bin/cold_open-base
rm $WB/crates/persia/examples/cold_open.rs
(cd $C/bin && sha256sum cold_open-base cold_open-head cold_open-impl) | tee $C/build/binaries-t45b.sha256
cmp -s $C/bin/cold_open-head $C/bin/cold_open-impl && fail "impl is the head binary"
echo BUILD45B OK
