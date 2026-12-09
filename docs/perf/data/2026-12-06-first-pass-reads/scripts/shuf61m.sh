#!/bin/sh
# 15.2.56, cycles by line (measurement only): a control for the relinks of shuf61.sh. `main` before #172
# (7c24d48: #169, #170, #171; worktree t57-main), the code the comparison harness read about 5 % slower on the
# warm `sorted` row (§9.9, §9.10), relinked the same way: its aligned adapter (§9.10's, final58/bin/main, checked
# by SHA-256 and found again in its target directory) linked <n> times with LLD's --shuffle-sections=.text*=<seed>.
# For each relink `top_sorted` and `Postings::advance` are compared with the unshuffled binary's as same61.pl
# compares two sides (GOT slots and anonymous constants by kind). At the end the target directory is put back to
# the unshuffled build (cargo finds its earlier output and links nothing) and compared. Taken after the review of
# the first two sessions asked whether the relinks see the difference the leaf was opened for.
# Usage: systemd-inhibit --what=idle:sleep shuf61m.sh <n>
# Corrected again, from the second review of #173 (2026-12-09): a negative check ("cmp -s A B && fail": the two
# must differ) passed when a file was missing (cmp exits 2); same() stops then. The committed outputs are unchanged.
set -u
T=/tmp/persia-wave8/t49; O=$T/final61; CG=/tmp/persia-wave8/cg; N=${1:?relinks}
W=/home/tomasito/dev/persia-wt; AL="-C llvm-args=-align-all-functions=6"; t=$T/target-align-main
TS='top_sortedINtNtB4_9interrupt13InterruptibleNtNtB6_4view11SegmentViewE'; ADV='8Postings7advance$'
fail() { echo "STOP: $*"; exit 1; }
same() { cmp -s "$1" "$2"; case $? in 0) return 0;; 1) return 1;; *) fail "cannot compare $1 with $2";; esac; }  # a missing file stops it
case $N in [1-9]|[1-9][0-9]) ;; *) fail "relinks: 1 to 99, not '$N'";; esac
[ "$(git -C $W/t57-main rev-parse --short=7 HEAD)" = 7c24d48 ] || fail "main worktree"
git -C $W/t57-main diff --quiet HEAD -- crates benches Cargo.toml Cargo.lock || fail "main's code differs"
(cd $T/final58/bin && grep ' main/adapter-persia-aligned$' $T/final58/SHA256SUMS | sha256sum -c --quiet) || fail "main's aligned adapter changed"
cmp -s $t/release/adapter-persia $T/final58/bin/main/adapter-persia-aligned || fail "the target directory does not hold main's aligned adapter"
mkdir -p $O/bin/main $O/bin/shuf-main $O/shuf
cp $T/final58/bin/main/adapter-persia-aligned $O/bin/main/ && cmp -s $T/final58/bin/main/adapter-persia-aligned $O/bin/main/adapter-persia-aligned || fail "copy of main's aligned adapter"
echo "== relinks $(date -Is)"
norm() { cut -f1,3 | sed -E 's/# <(_DYNAMIC|anon\.)[^>]*>/# <\1>/'; }
for f in ts adv; do [ $f = ts ] && re="$TS" || re="$ADV"
  $T/scripts/dis61.pl $O/bin/main/adapter-persia-aligned "$re" > $O/shuf/tmp-main.dis || fail "dis main $f"
  norm < $O/shuf/tmp-main.dis > $O/shuf/ref-main-$f.dis; [ -s $O/shuf/ref-main-$f.dis ] || fail "dis main $f (empty)"
done
: > $O/shuf/functions-main.tsv
s=1; while [ $s -le $N ]; do
  (cd $W/t57-main && RUSTFLAGS="$AL" CARGO_TARGET_DIR=$t $CG cargo rustc --release --manifest-path benches/compare/Cargo.toml -p adapter-persia --bin adapter-persia -- -C "link-arg=-Wl,--shuffle-sections=.text*=$s") > $O/shuf/link-main-$s.log 2>&1 || fail "link main $s"
  [ "$(grep -c '^ *Compiling ' $O/shuf/link-main-$s.log)" -le 1 ] || fail "link main $s compiled more than the adapter"
  b=$O/bin/shuf-main/adapter-persia-main-s$s
  cp $t/release/adapter-persia $b && cmp -s $t/release/adapter-persia $b || fail "copy main $s"
  same $b $O/bin/main/adapter-persia-aligned && fail "main seed $s: the shuffle changed nothing"
  for f in ts adv; do [ $f = ts ] && re="$TS" || re="$ADV"
    $T/scripts/dis61.pl $b "$re" > $O/shuf/tmp-main.dis || fail "dis main $s $f"
    norm < $O/shuf/tmp-main.dis | cmp -s - $O/shuf/ref-main-$f.dis || fail "main seed $s: $f is not the unshuffled function"
    printf 'main\t%s\t%s\t%s\n' $s $f "$(head -1 $O/shuf/tmp-main.dis | cut -f2)" >> $O/shuf/functions-main.tsv
  done
  s=$((s+1))
done
rm -f $O/shuf/tmp-main.dis
(cd $W/t57-main && RUSTFLAGS="$AL" CARGO_TARGET_DIR=$t $CG cargo build --release --manifest-path benches/compare/Cargo.toml -p adapter-persia) > $O/shuf/link-main-0.log 2>&1 || fail "link main back"
cmp -s $t/release/adapter-persia $O/bin/main/adapter-persia-aligned || fail "main: linked back, not §9.10's binary"
[ "$(ls $O/bin/shuf-main | wc -l)" = $N ] || fail "$(ls $O/bin/shuf-main | wc -l) relinks, not $N"
(cd $O/bin && sha256sum main/adapter-persia-aligned shuf-main/*) > $O/SHA256SUMS-shuf-main || fail sums
[ "$(wc -l < $O/SHA256SUMS-shuf-main)" = $((N + 1)) ] || fail "SHA256SUMS-shuf-main: $(wc -l < $O/SHA256SUMS-shuf-main) lines"
echo "SHUFM OK $(date -Is) ($N relinks)"
