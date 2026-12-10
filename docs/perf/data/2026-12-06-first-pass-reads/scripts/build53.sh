#!/bin/sh
# 15.2.53 step 1: the first_pass driver (15.2.49's, unchanged) at main 2fcd79d5 (worktree t53-main, plain) and the
# read log with the hint log and page-cache probes (scripts/readlog.rs, readprobe.rs; diff in instr53-*.diff) at main
# (t53-main-i) and at 196c6b1 (t53-base-i). One target directory per tree, seeded forward only (from builds of the
# same or an older tree). Each binary checked newer than the stamp, then copied to $T/bin with its SHA-256.
set -u
T=/tmp/persia-wave8/t53; T49=/tmp/persia-wave8/t49; CG=/tmp/persia-wave8/cg; W=/home/tomasito/dev/persia-wt
fail() { echo "STOP: $*"; exit 1; }
[ "$(git -C $W/t53-main rev-parse --short=8 HEAD)" = 2fcd79d5 ] || fail "t53-main not 2fcd79d5"
[ "$(git -C $W/t53-main-i rev-parse --short=8 HEAD)" = 2fcd79d5 ] || fail "t53-main-i not 2fcd79d5"
[ "$(git -C $W/t53-base-i rev-parse --short=8 HEAD)" = 196c6b18 ] || fail "t53-base-i not 196c6b1"
[ -z "$(git -C $W/t53-main status --porcelain --untracked-files=no)" ] || fail "t53-main dirty"
cp $T/scripts/first_pass.rs $W/t53-main/crates/persia/examples/first_pass.rs
for s in t53-main-i t53-base-i; do
  sed -e 's|^    // READLOG-OPEN$|    let _ = persia_engine::readlog::take();|' \
      -e 's|^    // READLOG-FIRST$|    print_readlog();|' -e 's|^            // READLOG-QUERY$|            print_readlog();|' \
      $T/scripts/first_pass.rs > $W/$s/crates/persia/examples/first_pass.rs
  cat $T/scripts/readlog-print.rs >> $W/$s/crates/persia/examples/first_pass.rs
  (cd $W/$s && git add -N crates/persia-engine/src/readlog.rs crates/persia-storage/src/readprobe.rs && git diff -- crates/persia-engine crates/persia-storage) > $T/scripts/instr53-${s#t53-}.diff
done
seed() { [ -d $2 ] || { [ -d $1 ] && cp -a $1 $2; }; }
seed $T49/target-head $T/target-main; seed $T49/target-head $T/target-main-i; seed $T49/target-instr $T/target-base-i
touch $T/build/stamp
for s in main main-i base-i; do
  (cd $W/t53-$s && CARGO_TARGET_DIR=$T/target-$s $CG cargo build --release -p persia --example first_pass) > $T/build/$s.log 2>&1 || fail "$s build"
  b=$T/target-$s/release/examples/first_pass
  [ -x $b ] && [ $b -nt $T/build/stamp ] || fail "missing or stale $b"
  cp $b $T/bin/first_pass-$s || fail copy
done
cp $T49/bin/first_pass-base $T/bin/first_pass-base; cp $T49/bin/pcache $T/bin/pcache
(cd $T/bin && sha256sum first_pass-base first_pass-main first_pass-main-i first_pass-base-i pcache) | tee $T/build/binaries.sha256
echo BUILD OK
