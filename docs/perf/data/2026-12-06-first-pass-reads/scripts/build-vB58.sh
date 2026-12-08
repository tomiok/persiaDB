#!/bin/sh
# 15.2.56, variant B of the split (scripts/exp58-B-touch-inlined.diff: `State::touch` inlined always too), built
# as the head's four binaries are (build-final58.sh): the adapter and the driver, as built and with every function
# aligned. The diff is applied to the head's two checkouts, the binaries built, the diff taken back, and both trees
# checked clean. The head's own binaries are final58/bin's, untouched. Usage: build-vB58.sh <head sha7>
set -u
T=/tmp/persia-wave8/t49; CG=/tmp/persia-wave8/cg; H=${1:?head sha7}; V=$T/inl/vB; D=$T/inl/exp58-B-touch-inlined.diff
R=/home/tomasito/dev/persia; W=/home/tomasito/dev/persia-wt; AL="-C llvm-args=-align-all-functions=6"
fail() { echo "STOP: $*"; exit 1; }
for c in $R $W/t49-head; do
  [ "$(git -C $c rev-parse --short=7 HEAD)" = $H ] || fail "$c is not at $H"
  [ -z "$(git -C $c status --porcelain --untracked-files=no)" ] || fail "$c dirty"
done
back() { for c in $R $W/t49-head; do patch -R -s $c/crates/persia-engine/src/segment/read/cache.rs < $D; done; }
for c in $R $W/t49-head; do patch -s $c/crates/persia-engine/src/segment/read/cache.rs < $D || { back; fail "patch $c"; }; done
grep -B3 'fn touch' $R/crates/persia-engine/src/segment/read/cache.rs | grep -q 'inline(always)' || { back; fail "diff not applied"; }
touch $V/stamp
ok=1
(cd $R && $CG cargo build --release --manifest-path benches/compare/Cargo.toml -p adapter-persia) > $V/build-adapter.log 2>&1 || ok=0
[ $ok = 1 ] && { (cd $R && RUSTFLAGS="$AL" CARGO_TARGET_DIR=$T/target-align-head $CG cargo build --release --manifest-path benches/compare/Cargo.toml -p adapter-persia) > $V/build-adapter-aligned.log 2>&1 || ok=0; }
[ $ok = 1 ] && { (cd $W/t49-head && CARGO_TARGET_DIR=$T/target-head $CG cargo build --release -p persia --example first_pass) > $V/build-driver.log 2>&1 || ok=0; }
[ $ok = 1 ] && { (cd $W/t49-head && RUSTFLAGS="$AL" CARGO_TARGET_DIR=$T/target-align-head $CG cargo build --release -p persia --example first_pass) > $V/build-driver-aligned.log 2>&1 || ok=0; }
back
for c in $R $W/t49-head; do [ -z "$(git -C $c status --porcelain --untracked-files=no)" ] || fail "$c not clean after the diff was taken back"; done
[ $ok = 1 ] || fail "a build failed (see $V/build-*.log)"
for f in $R/benches/compare/target/release/adapter-persia $T/target-align-head/release/adapter-persia $T/target-head/release/examples/first_pass $T/target-align-head/release/examples/first_pass; do
  [ $f -nt $V/stamp ] || fail "$f not rebuilt"; done
cp $R/benches/compare/target/release/adapter-persia $V/adapter-persia.new
cmp -s $V/adapter-persia.new $V/adapter-persia && echo "as-built adapter: the same bytes as the profiled vB" || echo "as-built adapter: DIFFERS from the profiled vB"
cp $T/target-align-head/release/adapter-persia $V/adapter-persia-aligned
cp $T/target-head/release/examples/first_pass $V/first_pass
cp $T/target-align-head/release/examples/first_pass $V/first_pass-aligned
cp $V/first_pass $T/bin/first_pass-vb; cp $V/first_pass-aligned $T/bin/first_pass-avb
for b in adapter-persia-aligned first_pass first_pass-aligned; do cmp -s $V/$b $T/final58/bin/head/$b && fail "vB's $b is the head's"; done
(cd $V && sha256sum adapter-persia adapter-persia.new adapter-persia-aligned first_pass first_pass-aligned) | tee $V/SHA256SUMS
echo "BUILD-VB OK $(date -Is)"
