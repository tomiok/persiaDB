#!/bin/sh
# t42 adapters of a worktree at a commit: build-adapter42.sh <label> <worktree> <short sha> <patch or -> <fp: yes|no>.
set -u
T=/tmp/persia-wave8/t42; O=$T/out; CG=/tmp/persia-wave8/cg; L=$1; W=$2; SHA=$3; P=$4; FP=$5
fail() { echo "STOP: $*"; exit 1; }
touch $O/build-adapter-$L.stamp
[ "$(git -C $W rev-parse --short=7 HEAD)" = $SHA ] || fail "$W not at $SHA"
if [ "$P" = - ]; then [ -z "$(git -C $W status --porcelain --untracked-files=no)" ] || fail "$W dirty"; else git -C $W diff | cmp -s - $P || fail "$W diff is not $P"; fi
cd $W && CARGO_TARGET_DIR=$T/target-$L $CG cargo build --release --manifest-path benches/compare/Cargo.toml -p adapter-persia > $O/build-adapter-$L.log 2>&1 || fail "adapter $L"
b=$T/target-$L/release/adapter-persia; [ -x $b ] && [ $b -nt $O/build-adapter-$L.stamp ] || fail "stale $b"; cp $b $T/bin/adapter-persia-$L
if [ $FP = yes ]; then
  cd $W && RUSTFLAGS="-C force-frame-pointers=yes" CARGO_TARGET_DIR=$T/target-fp-$L $CG cargo build --release --manifest-path benches/compare/Cargo.toml -p adapter-persia > $O/build-adapter-fp-$L.log 2>&1 || fail "fp adapter $L"
  b=$T/target-fp-$L/release/adapter-persia; [ -x $b ] && [ $b -nt $O/build-adapter-$L.stamp ] || fail "stale $b"; cp $b $T/bin/adapter-persia-fp-$L
fi
(cd $T/bin && sha256sum adapter-persia-$L $( [ $FP = yes ] && echo adapter-persia-fp-$L )) | tee $O/binaries-adapter-$L.sha256
