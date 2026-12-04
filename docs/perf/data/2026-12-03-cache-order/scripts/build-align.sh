#!/bin/sh
# Context: the base (t39-base) and head (main) bench `search` binaries with every function 64-byte aligned, own target dirs.
set -u
R=/home/tomasito/dev/persia; T=/tmp/persia-wave8/t39; O=$T/out; CG=/tmp/persia-wave8/cg; B=/home/tomasito/dev/persia-wt/t39-base
fail() { echo "STOP: $*"; exit 1; }
touch $O/build-align.stamp
[ "$(git -C $R rev-parse --short=7 HEAD)" = a7ed4c2 ] && [ -z "$(git -C $R status --porcelain --untracked-files=no)" ] || fail head
cd $B && RUSTFLAGS="-C llvm-args=-align-all-functions=6" CARGO_TARGET_DIR=$T/target-align-base $CG cargo bench -p persia-engine --bench search --no-run > $O/build-align-base.log 2>&1 || fail base
cd $R && RUSTFLAGS="-C llvm-args=-align-all-functions=6" CARGO_TARGET_DIR=$T/target-align-head $CG cargo bench -p persia-engine --bench search --no-run > $O/build-align-head.log 2>&1 || fail head
for s in base head; do b=$(ls -t $T/target-align-$s/release/deps/search-* | grep -v '\.d$' | head -1); [ -x "$b" ] && [ "$b" -nt $O/build-align.stamp ] || fail "stale $s"; cp $b $T/bin/search-$s-align; done
(cd $T/bin && sha256sum search-base-align search-head-align) > $O/binaries-align.sha256; cat $O/binaries-align.sha256
