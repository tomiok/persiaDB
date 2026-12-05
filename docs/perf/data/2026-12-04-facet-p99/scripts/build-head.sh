#!/bin/sh
# t42: the working tree's plain and frame-pointer adapters (target-head, target-fp-head) copied as <tag>: build-head.sh <tag>.
set -u
T=/tmp/persia-wave8/t42; O=$T/out; CG=/tmp/persia-wave8/cg; R=/home/tomasito/dev/persia; TAG=$1
fail() { echo "STOP: $*"; exit 1; }
touch $O/build-$TAG.stamp; cd $R
git diff > $O/build-$TAG.diff; git rev-parse HEAD > $O/build-$TAG.head
CARGO_TARGET_DIR=$T/target-head $CG cargo build --release --manifest-path benches/compare/Cargo.toml -p adapter-persia > $O/build-$TAG.log 2>&1 || fail "plain build"
RUSTFLAGS="-C force-frame-pointers=yes" CARGO_TARGET_DIR=$T/target-fp-head $CG cargo build --release --manifest-path benches/compare/Cargo.toml -p adapter-persia > $O/build-fp-$TAG.log 2>&1 || fail "fp build"
for x in head fp-head; do b=$T/target-$x/release/adapter-persia; [ -x $b ] && [ $b -nt $O/build-$TAG.stamp ] || fail "missing or stale $b"; done
cp $T/target-head/release/adapter-persia $T/bin/adapter-persia-$TAG && cp $T/target-fp-head/release/adapter-persia $T/bin/adapter-persia-fp-$TAG || fail copy
(cd $T/bin && sha256sum adapter-persia-$TAG adapter-persia-fp-$TAG) | tee $O/binaries-$TAG.sha256
