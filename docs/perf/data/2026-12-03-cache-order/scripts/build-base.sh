#!/bin/sh
# 15.2.39 before-measurement builds at origin/main e18bd82: the plain adapter (t39-base worktree, own target dir),
# the instrumented adapter (t39-instr worktree, instr.patch, own target dir), the frame-pointer adapter (t39-base,
# own target dir). One cargo job at a time through cg; each exit status and binary freshness checked.
set -u
T=/tmp/persia-wave8/t39; O=$T/out; CG=/tmp/persia-wave8/cg
B=/home/tomasito/dev/persia-wt/t39-base; I=/home/tomasito/dev/persia-wt/t39-instr
fail() { echo "STOP: $*"; exit 1; }
touch $O/build-base.stamp
[ "$(git -C $B rev-parse --short=7 HEAD)" = e18bd82 ] || fail "base worktree not at e18bd82"
[ -z "$(git -C $B status --porcelain --untracked-files=no)" ] || fail "base worktree dirty"
[ "$(git -C $I rev-parse --short=7 HEAD)" = e18bd82 ] || fail "instr worktree not at e18bd82"
echo "build start $(date -Is)"
cd $B && CARGO_TARGET_DIR=$T/target-base $CG cargo build --release --manifest-path benches/compare/Cargo.toml -p adapter-persia > $O/build-adapter-base.log 2>&1 || fail "base adapter build"
echo "base adapter built $(date -Is)"
cd $I && CARGO_TARGET_DIR=$T/target-instr $CG cargo build --release --manifest-path benches/compare/Cargo.toml -p adapter-persia > $O/build-adapter-instr.log 2>&1 || fail "instr adapter build"
echo "instr adapter built $(date -Is)"
cd $B && RUSTFLAGS="-C force-frame-pointers=yes" CARGO_TARGET_DIR=$T/target-fp $CG cargo build --release --manifest-path benches/compare/Cargo.toml -p adapter-persia > $O/build-adapter-fp.log 2>&1 || fail "fp adapter build"
echo "fp adapter built $(date -Is)"
for x in base instr fp; do b=$T/target-$x/release/adapter-persia; [ -x $b ] && [ $b -nt $O/build-base.stamp ] || fail "missing or stale $b"; cp $b $T/bin/adapter-persia-$x || fail "copy $x"; done
cmp -s $T/bin/adapter-persia-base $T/bin/adapter-persia-instr && fail "instr = base"
(cd $T/bin && sha256sum adapter-persia-base adapter-persia-instr adapter-persia-fp) > $O/binaries-before.sha256
cat $O/binaries-before.sha256; echo "builds done $(date -Is)"
