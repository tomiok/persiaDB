#!/bin/sh
# 15.2.49 phase 1: the first_pass driver against the prototype worktree (t49-proto: scripts/proto49.diff over
# origin/main 196c6b1, every option behind the environment variable P49). Usage: build-proto49.sh <name>
# (the binary is $T/bin/first_pass-p-<name>; a side p-<name>-rw runs it with P49 from scripts/env-p-<name>).
set -u
T=/tmp/persia-wave8/t49; CG=/tmp/persia-wave8/cg; W=/home/tomasito/dev/persia-wt; N=${1:?name}
fail() { echo "STOP: $*"; exit 1; }
[ "$(git -C $W/t49-proto rev-parse --short=7 HEAD)" = 196c6b1 ] || fail "proto not on 196c6b1"
sed -e "s|^    // READLOG-OPEN\$|    let _ = persia_engine::readlog::take();|" -e "s|^    // READLOG-FIRST\$|    print_readlog();|" -e "s|^            // READLOG-QUERY\$|            print_readlog();|" $T/scripts/first_pass.rs > $W/t49-proto/crates/persia/examples/first_pass.rs
cat $T/scripts/readlog-print.rs >> $W/t49-proto/crates/persia/examples/first_pass.rs
(cd $W/t49-proto && git add -N crates/persia-engine/src/readlog.rs)
(cd $W/t49-proto && git add -N crates/persia-format/src/p49.rs && git diff -- crates) > $T/scripts/proto49-$N.diff
touch $T/build/stamp-proto
(cd $W/t49-proto && CARGO_TARGET_DIR=$T/target-proto $CG cargo build --release -p persia --example first_pass) > $T/build/proto-$N.log 2>&1 || fail "proto build (see $T/build/proto-$N.log)"
b=$T/target-proto/release/examples/first_pass
[ -x $b ] && [ $b -nt $T/build/stamp-proto ] || fail "missing or stale $b"
cp $b $T/bin/first_pass-p-$N
(cd $T/bin && sha256sum first_pass-p-$N) | tee -a $T/build/binaries.sha256
echo BUILD OK
