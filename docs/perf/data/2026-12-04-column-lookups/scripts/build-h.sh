#!/bin/sh
# t40 builds at a head commit: build-h.sh <label> <sha7> <worktree> <instr worktree or -> <instr patch or ->
# the plain adapter (target-<label>), the frame-pointer adapter (target-fp-<label>), the counting adapter
# (target-instr-<label>) and the bench binaries (build-bench.sh). Exit status and freshness checked.
set -u
T=/tmp/persia-wave8/t40; O=$T/out; CG=/tmp/persia-wave8/cg; L=$1; SHA=$2; W=$3; I=$4; IP=$5
fail() { echo "STOP: $*"; exit 1; }
touch $O/build-$L.stamp
[ "$(git -C $W rev-parse --short=7 HEAD)" = $SHA ] && [ -z "$(git -C $W status --porcelain --untracked-files=no)" ] || fail "$W not clean at $SHA"
echo "build $L start $(date -Is)"
cd $W && CARGO_TARGET_DIR=$T/target-$L $CG cargo build --release --manifest-path benches/compare/Cargo.toml -p adapter-persia > $O/build-adapter-$L.log 2>&1 || fail "adapter $L"
cd $W && RUSTFLAGS="-C force-frame-pointers=yes" CARGO_TARGET_DIR=$T/target-fp-$L $CG cargo build --release --manifest-path benches/compare/Cargo.toml -p adapter-persia > $O/build-adapter-fp-$L.log 2>&1 || fail "fp adapter $L"
list="$L fp-$L"
if [ "$I" != - ]; then
  [ "$(git -C $I rev-parse --short=7 HEAD)" = $SHA ] || fail "$I not at $SHA"; git -C $I diff | cmp -s - $IP || fail "$I diff is not $IP"
  cd $I && CARGO_TARGET_DIR=$T/target-instr-$L $CG cargo build --release --manifest-path benches/compare/Cargo.toml -p adapter-persia > $O/build-adapter-instr-$L.log 2>&1 || fail "instr adapter $L"
  list="$list instr-$L"
fi
for x in $list; do b=$T/target-$x/release/adapter-persia; [ -x $b ] && [ $b -nt $O/build-$L.stamp ] || fail "missing or stale $b"; cp $b $T/bin/adapter-persia-$x; done
(cd $T/bin && for x in $list; do sha256sum adapter-persia-$x; done) > $O/binaries-$L.sha256
$T/build-bench.sh $L $W $SHA - || fail "benches $L"
cat $O/binaries-$L.sha256; echo "build $L done $(date -Is)"
