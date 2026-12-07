#!/bin/sh
# 15.2.49 phase 1: the first_pass driver at origin/main 196c6b1 (worktree t49-base, untracked example of persia), its
# instrumented copy (worktree t49-instr: scripts/instr49.diff, every ranged read logged), and frame-pointer builds of
# both for call graphs. One target directory per tree.
set -u
T=/tmp/persia-wave8/t49; CG=/tmp/persia-wave8/cg; W=/home/tomasito/dev/persia-wt
fail() { echo "STOP: $*"; exit 1; }
[ "$(git -C $W/t49-base rev-parse --short=7 HEAD)" = 196c6b1 ] || fail "base not 196c6b1"
[ -z "$(git -C $W/t49-base status --porcelain --untracked-files=no)" ] || fail "base dirty"
cp $T/scripts/first_pass.rs $W/t49-base/crates/persia/examples/first_pass.rs
sed -e 's|^    // READLOG-OPEN$|    let _ = persia_engine::readlog::take();|' \
    -e 's|^    // READLOG-FIRST$|    print_readlog();|' -e 's|^            // READLOG-QUERY$|            print_readlog();|' \
    $T/scripts/first_pass.rs > $W/t49-instr/crates/persia/examples/first_pass.rs
cat $T/scripts/readlog-print.rs >> $W/t49-instr/crates/persia/examples/first_pass.rs
(cd $W/t49-instr && git add -N crates/persia-engine/src/readlog.rs && git diff -- crates/persia-engine) > $T/scripts/instr49.diff
touch $T/build/stamp
for side in base instr; do
  (cd $W/t49-$side && CARGO_TARGET_DIR=$T/target-$side $CG cargo build --release -p persia --example first_pass) > $T/build/$side.log 2>&1 || fail "$side build"
  (cd $W/t49-$side && CARGO_TARGET_DIR=$T/target-fp-$side RUSTFLAGS="-C force-frame-pointers=yes" CARGO_PROFILE_RELEASE_DEBUG=line-tables-only $CG cargo build --release -p persia --example first_pass) > $T/build/fp-$side.log 2>&1 || fail "fp $side build"
done
for x in base instr fp-base fp-instr; do
  b=$T/target-$x/release/examples/first_pass
  [ -x $b ] && [ $b -nt $T/build/stamp ] || fail "missing or stale $b"
  cp $b $T/bin/first_pass-$x || fail copy
done
(cd $T/bin && sha256sum first_pass-base first_pass-instr first_pass-fp-base first_pass-fp-instr pcache) | tee $T/build/binaries.sha256
echo BUILD OK
