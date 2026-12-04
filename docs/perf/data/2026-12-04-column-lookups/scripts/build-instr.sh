#!/bin/sh
# t40 counting adapter at 9702683 + instr40.patch (t40-instr worktree, target-instr). Exit status and freshness checked.
set -u
T=/tmp/persia-wave8/t40; O=$T/out; CG=/tmp/persia-wave8/cg; I=/home/tomasito/dev/persia-wt/t40-instr
fail() { echo "STOP: $*"; exit 1; }
touch $O/build-instr.stamp
[ "$(git -C $I rev-parse --short=7 HEAD)" = 9702683 ] || fail "instr worktree not at 9702683"
git -C $I diff | cmp -s - $T/scripts/instr40.patch || fail "instr worktree diff is not instr40.patch"
echo "build start $(date -Is)"
cd $I && CARGO_TARGET_DIR=$T/target-instr $CG cargo build --release --manifest-path benches/compare/Cargo.toml -p adapter-persia > $O/build-adapter-instr.log 2>&1 || fail "instr adapter build"
b=$T/target-instr/release/adapter-persia; [ -x $b ] && [ $b -nt $O/build-instr.stamp ] || fail "missing or stale $b"
cp $b $T/bin/adapter-persia-instr-base || fail copy
cmp -s $T/bin/adapter-persia-instr-base $T/bin/adapter-persia-base && fail "instr = base"
(cd $T/bin && sha256sum adapter-persia-instr-base) > $O/binaries-instr-base.sha256; cat $O/binaries-instr-base.sha256; echo "build done $(date -Is)"
