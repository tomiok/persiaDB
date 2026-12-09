#!/bin/sh
# 15.2.56, cycles by line, the maintainer's step E: the head's binaries the two gaps need, built before anything is
# timed. (a) The head's adapter as the harness runs it (the compare workspace built whole, as build-final58.sh
# built §9.10's), at 4f00e71's engine code (the PR's branch changes docs only), in a target directory of its own
# seeded from target-main (7c24d48, an older tree: seeded forward); kept as final61/bin/ws/head/adapter-persia.
# (b) The head's adapter built alone as built, relinked 48 times with the sections shuffled (shuf61u.sh head 48).
# Usage: systemd-inhibit --what=idle:sleep build61h.sh
# Corrected after its runs, from the second review of #173 (2026-12-09): a negative check ("cmp -s A B && fail":
# the two must differ) passed when a file was missing (cmp exits 2); same() stops then. The committed outputs are
# unchanged.
# Corrected again, from vortex-v2's review of #173 (2026-12-09): the stamp is made only when it is missing, as in
# build61.sh (touched on every run, a rerun after a stop, with nothing left for cargo to build, read "not built").
# The committed outputs are unchanged.
set -u
T=/tmp/persia-wave8/t49; O=$T/final61; CG=/tmp/persia-wave8/cg; R=/home/tomasito/dev/persia; t=$T/target-head-ws
fail() { echo "STOP: $*"; exit 1; }
same() { cmp -s "$1" "$2"; case $? in 0) return 0;; 1) return 1;; *) fail "cannot compare $1 with $2";; esac; }  # a missing file stops it
git -C $R diff --quiet 4f00e71 -- crates benches Cargo.toml Cargo.lock || fail "head's code is not 4f00e71's"
[ -z "$(git -C $R status --porcelain --untracked-files=no)" ] || fail "head tree dirty"
[ -d $t ] || { cp -a $T/target-main $t || fail "seed $t"; }
mkdir -p $O/bin/ws/head; [ -e $O/stamp-head-ws ] || touch $O/stamp-head-ws   # once per session, as build61.sh: a rerun keeps it
echo "== head ws $(date -Is)"
(cd $R && CARGO_TARGET_DIR=$t $CG cargo build --release --manifest-path benches/compare/Cargo.toml --workspace) > $O/build-head-ws.log 2>&1 || fail "head ws"
[ $t/release/adapter-persia -nt $O/stamp-head-ws ] || fail "head ws: not built"
cp $t/release/adapter-persia $O/bin/ws/head/adapter-persia && cmp -s $t/release/adapter-persia $O/bin/ws/head/adapter-persia || fail "copy head ws"
same $O/bin/ws/head/adapter-persia $O/bin/head/adapter-persia-alone && fail "head ws is the build alone"
same $O/bin/ws/head/adapter-persia $O/bin/ws/main/adapter-persia && fail "head ws is main's"
(cd $O/bin && sha256sum ws/head/adapter-persia) > $O/SHA256SUMS-ws-head || fail sums
echo "== head unaligned relinks $(date -Is)"
$T/scripts/shuf61u.sh head 48 || fail "shuf61u head"
(cd $O/bin && sha256sum shufu/adapter-persia-head-u*) > $O/SHA256SUMS-shufu-head || fail sums
[ "$(wc -l < $O/SHA256SUMS-shufu-head)" = 48 ] || fail "SHA256SUMS-shufu-head: $(wc -l < $O/SHA256SUMS-shufu-head) lines"
echo "BUILD61H OK $(date -Is)"
