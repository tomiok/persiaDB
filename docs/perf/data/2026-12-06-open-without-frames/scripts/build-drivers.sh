#!/bin/sh
# 15.2.43 phase 1: the cold_open driver at origin/main 9c0dfa1 (worktree t43-head, untracked example), its
# instrumented copy (worktree t43-instr: #165's instr-after.diff, conflicts resolved for 15.2.45's read_at), and a
# frame-pointer build of the head driver for call graphs. One target directory per tree.
set -u
T=/tmp/persia-wave8/t43; CG=/tmp/persia-wave8/cg; W=/home/tomasito/dev/persia-wt
fail() { echo "STOP: $*"; exit 1; }
for side in head instr; do
  git -C $W/t43-$side rev-parse HEAD > $T/build/$side.head
  git -C $W/t43-$side status --porcelain > $T/build/$side.status
done
[ "$(cat $T/build/head.head)" = "$(git -C $W/t43-head rev-parse 9c0dfa1)" ] || fail "head not 9c0dfa1"
cp $T/scripts/cold_open43.rs $W/t43-head/crates/persia/examples/cold_open.rs
sed 's|^    // STEPS$|    print_steps();|' $T/scripts/cold_open43.rs > $W/t43-instr/crates/persia/examples/cold_open.rs
cat >> $W/t43-instr/crates/persia/examples/cold_open.rs <<'EOS'

fn print_steps() {
    print!(",\"steps\":[");
    for (i, (name, ns, n)) in persia_format::steptime::take().into_iter().enumerate() {
        if i > 0 { print!(","); }
        print!("[\"{name}\",{:.3},{n}]", ns as f64 / 1e6);
    }
    print!("]");
}
EOS
git -C $W/t43-instr diff --cached > $T/build/instr.diff
touch $T/build/stamp
(cd $W/t43-head && CARGO_TARGET_DIR=$T/target-head $CG cargo build --release -p persia --example cold_open) > $T/build/head.log 2>&1 || fail "head build"
(cd $W/t43-instr && CARGO_TARGET_DIR=$T/target-instr $CG cargo build --release -p persia --example cold_open) > $T/build/instr.log 2>&1 || fail "instr build"
(cd $W/t43-head && CARGO_TARGET_DIR=$T/target-fp RUSTFLAGS="-C force-frame-pointers=yes" CARGO_PROFILE_RELEASE_DEBUG=line-tables-only $CG cargo build --release -p persia --example cold_open) > $T/build/fp.log 2>&1 || fail "fp build"
for x in head instr fp; do
  b=$T/target-$x/release/examples/cold_open
  [ -x $b ] && [ $b -nt $T/build/stamp ] || fail "missing or stale $b"
  cp $b $T/bin/cold_open-$x || fail copy
done
(cd $T/bin && sha256sum cold_open-head cold_open-instr cold_open-fp pcache) | tee $T/build/binaries.sha256
echo BUILD OK
