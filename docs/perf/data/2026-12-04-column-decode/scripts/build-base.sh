#!/bin/sh
# t40 before-measurement builds at origin/main 9702683 (t40-base worktree): the plain adapter (target-base) and the
# frame-pointer adapter (target-fp-base). One cargo job at a time through cg; exit status and freshness checked.
set -u
T=/tmp/persia-wave8/t40; O=$T/out; CG=/tmp/persia-wave8/cg; B=/home/tomasito/dev/persia-wt/t40-base
fail() { echo "STOP: $*"; exit 1; }
touch $O/build-base.stamp
[ "$(git -C $B rev-parse --short=7 HEAD)" = 9702683 ] || fail "base worktree not at 9702683"
[ -z "$(git -C $B status --porcelain --untracked-files=no)" ] || fail "base worktree dirty"
echo "build start $(date -Is)"
cd $B && CARGO_TARGET_DIR=$T/target-base $CG cargo build --release --manifest-path benches/compare/Cargo.toml -p adapter-persia > $O/build-adapter-base.log 2>&1 || fail "base adapter build"
echo "base adapter built $(date -Is)"
cd $B && RUSTFLAGS="-C force-frame-pointers=yes" CARGO_TARGET_DIR=$T/target-fp-base $CG cargo build --release --manifest-path benches/compare/Cargo.toml -p adapter-persia > $O/build-adapter-fp-base.log 2>&1 || fail "fp adapter build"
echo "fp adapter built $(date -Is)"
for x in base fp-base; do b=$T/target-$x/release/adapter-persia; [ -x $b ] && [ $b -nt $O/build-base.stamp ] || fail "missing or stale $b"; cp $b $T/bin/adapter-persia-$x || fail "copy $x"; done
cmp -s $T/bin/adapter-persia-base $T/bin/adapter-persia-fp-base && fail "fp = base"
(cd $T/bin && sha256sum adapter-persia-base adapter-persia-fp-base) > $O/binaries-base.sha256
cat $O/binaries-base.sha256; echo "builds done $(date -Is)"
