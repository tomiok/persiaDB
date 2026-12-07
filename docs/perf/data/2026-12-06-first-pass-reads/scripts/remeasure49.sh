#!/bin/sh
# 15.2.49: everything measured again at the head that moved the block cache's miss count out of line (167e074), in
# one chain, each step after the one before: the mutation check of the moved line, the driver rebuilt at the head
# (and aligned), the driver's runs (the protocols of t49p, t49q, t49r), the `sorted` rounds as measured and aligned,
# criterion before/after, then the four comparison runs. Usage: remeasure49.sh <head sha7>
set -u
T=/tmp/persia-wave8/t49; S=$T/scripts; CG=/tmp/persia-wave8/cg; W=/home/tomasito/dev/persia-wt; H=${1:?head sha7}
fail() { echo "STOP: $*"; exit 1; }
step() { echo "== $1 $(date -Is)"; }
step mutation; $S/mut49.sh $S/mutants49-run4.txt || fail mutation
step build; $S/build-head49.sh $H || fail build
[ "$(git -C $W/t49-head rev-parse --short=7 HEAD)" = $H ] || fail "worktree not at $H"
(cd $W/t49-head && RUSTFLAGS="-C llvm-args=-align-all-functions=6" CARGO_TARGET_DIR=$T/target-align-head $CG cargo build --release -p persia --example first_pass) \
  > $T/build/drv-align-head2.log 2>&1 || fail "aligned build"
cp $T/target-align-head/release/examples/first_pass $T/bin/first_pass-ahead2
cmp -s $T/bin/first_pass-ahead2 $T/bin/first_pass-ahead && fail "aligned head unchanged"
(cd $T/bin && sha256sum first_pass-base first_pass-head first_pass-abase first_pass-ahead2) | tee $T/build/binaries-head2.sha256
step t49x; $S/run49.sh t49x 15 5 base-rw base-ro head-rw head-ro || fail t49x
step t49y; $S/run49.sh t49y 7 3 base-rw-pass head-rw-pass base-ro-pass head-ro-pass || fail t49y
step t49z; $S/run49.sh t49z 0 7 base-rw-pass5 head-rw-pass5 base-ro-pass5 head-ro-pass5 || fail t49z
step t49ab; $S/sorted49.sh t49ab 20 base head || fail t49ab
step t49ac; $S/sorted49.sh t49ac 20 abase ahead2 || fail t49ac
step bench; $S/bench49.sh after49b $H || fail bench
step compare; $S/compare49b.sh $H || fail compare
step done
