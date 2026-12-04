#!/bin/sh
# 15.2.39 after-measurement builds: base (e18bd82, t39-base worktree, target-base) bench `search` and counters; head
# (a7ed4c2, main checkout, its target dir) bench `search`, counters and adapter; the head frame-pointer adapter
# (target-fp-head); the head instrumented adapter (t39-instr-head worktree, instr-head.patch, target-instr).
# One cargo job at a time through cg; exit statuses and freshness checked; binaries copied with their hashes.
set -u
R=/home/tomasito/dev/persia; T=/tmp/persia-wave8/t39; O=$T/out; CG=/tmp/persia-wave8/cg
B=/home/tomasito/dev/persia-wt/t39-base; I=/home/tomasito/dev/persia-wt/t39-instr-head
fail() { echo "STOP: $*"; exit 1; }
touch $O/build-after.stamp
[ "$(git -C $B rev-parse --short=7 HEAD)" = e18bd82 ] && [ -z "$(git -C $B status --porcelain --untracked-files=no)" ] || fail "base worktree"
[ "$(git -C $R rev-parse --short=7 HEAD)" = a7ed4c2 ] && [ -z "$(git -C $R status --porcelain --untracked-files=no)" ] || fail "head checkout"
[ "$(git -C $I rev-parse --short=7 HEAD)" = a7ed4c2 ] || fail "instr-head worktree"
echo "build start $(date -Is)"
cd $B
CARGO_TARGET_DIR=$T/target-base $CG cargo bench -p persia-engine --bench search --no-run > $O/build-bench-base.log 2>&1 || fail "base bench"
CARGO_TARGET_DIR=$T/target-base $CG cargo test --release -p persia-engine --features test-hooks --test search_counters --no-run > $O/build-counters-base.log 2>&1 || fail "base counters"
echo "base built $(date -Is)"
cd $R
CARGO_TARGET_DIR=$R/target $CG cargo bench -p persia-engine --bench search --no-run > $O/build-bench-head.log 2>&1 || fail "head bench"
CARGO_TARGET_DIR=$R/target $CG cargo test --release -p persia-engine --features test-hooks --test search_counters --no-run > $O/build-counters-head.log 2>&1 || fail "head counters"
CARGO_TARGET_DIR=$R/target $CG cargo build --release --manifest-path benches/compare/Cargo.toml -p adapter-persia > $O/build-adapter-head.log 2>&1 || fail "head adapter"
RUSTFLAGS="-C force-frame-pointers=yes" CARGO_TARGET_DIR=$T/target-fp-head $CG cargo build --release --manifest-path benches/compare/Cargo.toml -p adapter-persia > $O/build-adapter-fp-head.log 2>&1 || fail "head fp adapter"
echo "head built $(date -Is)"
cd $I && CARGO_TARGET_DIR=$T/target-instr $CG cargo build --release --manifest-path benches/compare/Cargo.toml -p adapter-persia > $O/build-adapter-instr-head.log 2>&1 || fail "instr head adapter"
echo "instr head built $(date -Is)"
newest() { ls -t $1 2>/dev/null | grep -v '\.d$' | head -1; }
cp_fresh() { [ -x "$1" ] && [ "$1" -nt $O/build-after.stamp ] || fail "missing or stale $1"; cp "$1" $T/bin/$2 || fail "copy $2"; }
cp_fresh "$(newest "$T/target-base/release/deps/search-*")" search-base
cp_fresh "$(newest "$T/target-base/release/deps/search_counters-*")" counters-base
cp_fresh "$(newest "$R/target/release/deps/search-*")" search-head
cp_fresh "$(newest "$R/target/release/deps/search_counters-*")" counters-head
cp_fresh $R/target/release/adapter-persia adapter-persia-head
cp_fresh $T/target-fp-head/release/adapter-persia adapter-persia-fp-head
cp_fresh $T/target-instr/release/adapter-persia adapter-persia-instr-head
cmp -s $T/bin/search-base $T/bin/search-head && fail "search base = head"
cmp -s $T/bin/adapter-persia-base $T/bin/adapter-persia-head && fail "adapter base = head"
(cd $T/bin && sha256sum search-base counters-base search-head counters-head adapter-persia-head adapter-persia-fp-head adapter-persia-instr-head) > $O/binaries-after.sha256
cat $O/binaries-after.sha256; echo "builds done $(date -Is)"
