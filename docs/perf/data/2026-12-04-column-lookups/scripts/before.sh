#!/bin/sh
# t40 before chain at origin/main 9702683: the persia-format `blocks` bench binary (t40-base, target-fmt-base), then
# m40.sh before (counts, warm profiles, records), bench40.sh before (base bench binaries), and the `for_block` group of
# the format bench (context: one value read against a whole block decoded, per width).
set -u
T=/tmp/persia-wave8/t40; O=$T/out; CG=/tmp/persia-wave8/cg; B=/home/tomasito/dev/persia-wt/t40-base
fail() { echo "STOP: $*"; exit 1; }
grep -q "bench build base done" $O/build-bench-base.out || fail "base benches not built"
touch $O/build-fmt-base.stamp
[ "$(git -C $B rev-parse --short=7 HEAD)" = 9702683 ] && [ -z "$(git -C $B status --porcelain --untracked-files=no)" ] || fail "base worktree"
cd $B && CARGO_TARGET_DIR=$T/target-fmt-base $CG cargo bench -p persia-format --bench blocks --no-run > $O/build-fmt-base.log 2>&1 || fail "fmt bench build"
b=$(ls -t $T/target-fmt-base/release/deps/blocks-* | grep -v '\.d$' | head -1); [ -x "$b" ] && [ "$b" -nt $O/build-fmt-base.stamp ] || fail "stale fmt bench $b"
cp $b $T/bin/bench-blocks-base; sha256sum $T/bin/bench-blocks-base | tee -a $O/binaries-bench-base.sha256
$T/m40.sh before $T/bin/adapter-persia-base $T/bin/adapter-persia-fp-base $T/bin/adapter-persia-instr-base || fail "m40 before"
$T/bench40.sh before base || fail "bench40 before"
$T/machine-state.sh "before bench blocks for_block" > /dev/null
cd $T && CRITERION_HOME=$T/criterion/blocks $T/bin/bench-blocks-base --bench --save-baseline before '^for_block/' > $O/bench/blocks-before.log 2>&1; s=$?
$T/machine-state.sh "after bench blocks for_block exit $s" > /dev/null; echo "bench blocks before exit $s $(date -Is)"; [ $s = 0 ] || fail "for_block bench"
echo "before chain done $(date -Is)"
