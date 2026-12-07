#!/bin/sh
# 15.2.56 in 15.2.49's PR: the per-thread count moved out of the block cache's lookup into an out-of-line read of the
# segment's source. Everything measured at that head against the base 196c6b1, each step after the one before: the
# driver rebuilt as built and with every function aligned, the driver's runs (the protocols of t49p, t49q, t49r),
# the `sorted` rounds as built and aligned, criterion before/after. The comparison runs are compare57.sh.
# Usage: remeasure57.sh <head sha7>
set -u
T=/tmp/persia-wave8/t49; S=$T/scripts; CG=/tmp/persia-wave8/cg; W=/home/tomasito/dev/persia-wt; H=${1:?head sha7}
fail() { echo "STOP: $*"; exit 1; }
step() { echo "== $1 $(date -Is)"; }
step build; $S/build-head49.sh $H || fail build
[ "$(git -C $W/t49-head rev-parse --short=7 HEAD)" = $H ] || fail "worktree not at $H"
(cd $W/t49-head && RUSTFLAGS="-C llvm-args=-align-all-functions=6" CARGO_TARGET_DIR=$T/target-align-head $CG cargo build --release -p persia --example first_pass) \
  > $T/build/drv-align-head3.log 2>&1 || fail "aligned build"
cp $T/target-align-head/release/examples/first_pass $T/bin/first_pass-ahead3
cmp -s $T/bin/first_pass-ahead3 $T/bin/first_pass-ahead2 && fail "aligned head unchanged"
(cd $T/bin && sha256sum first_pass-base first_pass-head first_pass-abase first_pass-ahead3) | tee $T/build/binaries-head3.sha256
step t57p; $S/run49.sh t57p 15 5 base-rw base-ro head-rw head-ro || fail t57p
step t57q; $S/run49.sh t57q 7 3 base-rw-pass head-rw-pass base-ro-pass head-ro-pass || fail t57q
step t57r; $S/run49.sh t57r 0 7 base-rw-pass5 head-rw-pass5 base-ro-pass5 head-ro-pass5 || fail t57r
step t57s; $S/sorted49.sh t57s 20 base head || fail t57s
step t57t; $S/sorted49.sh t57t 20 abase ahead3 || fail t57t
step bench; $S/bench49.sh after57 $H || fail bench
step done
