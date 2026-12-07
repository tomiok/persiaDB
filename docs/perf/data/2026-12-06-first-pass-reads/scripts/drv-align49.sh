#!/bin/sh
# 15.2.49: placement check of the driver's block-cache-warm rows (run t49r read them +1.4 to +2.9 % read-only at the
# head): the first_pass driver rebuilt at the base and at the head with every function 64-byte aligned
# (-C llvm-args=-align-all-functions=6), in the aligned target directories of ab-align49.sh, then t49r's warm run
# again on those binaries (run49.sh: 7 warm runs of five passes per side). Usage: drv-align49.sh <label>
set -u
T=/tmp/persia-wave8/t49; CG=/tmp/persia-wave8/cg; W=/home/tomasito/dev/persia-wt; L=${1:?label}
fail() { echo "STOP: $*"; exit 1; }
build() { # side worktree target sha7
  [ "$(git -C $2 rev-parse --short=7 HEAD)" = $4 ] || fail "$1 is not at $4"
  cmp -s $2/crates/persia/examples/first_pass.rs $T/scripts/first_pass.rs || fail "$1 example differs"
  touch $T/build/stamp-align-$1
  (cd $2 && RUSTFLAGS="-C llvm-args=-align-all-functions=6" CARGO_TARGET_DIR=$3 $CG cargo build --release -p persia --example first_pass) \
    > $T/build/drv-align-$1.log 2>&1 || fail "build $1"
  b=$3/release/examples/first_pass
  [ -x $b ] && [ $b -nt $T/build/stamp-align-$1 ] || fail "missing or stale $b"
  cp $b $T/bin/first_pass-a$1
}
build base $W/t49-base $T/target-align-base 196c6b1
build head $W/t49-head $T/target-align-head 10aa49f
cmp -s $T/bin/first_pass-abase $T/bin/first_pass-ahead && fail "same binary"
(cd $T/bin && sha256sum first_pass-abase first_pass-ahead) | tee $T/build/binaries-drv-align.sha256
$T/scripts/run49.sh $L 0 7 abase-rw-pass5 ahead-rw-pass5 abase-ro-pass5 ahead-ro-pass5 || fail run
$T/scripts/warm49.sh $L > $T/runs/$L-warm.tsv || fail table
echo "DRV ALIGN OK"
