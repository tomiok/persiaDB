#!/bin/sh
# 15.2.56, cycles by line (measurement only): the same object code in other places. The aligned adapter of each
# side (build61.sh's `aligned`: -C llvm-args=-align-all-functions=6, benches/compare, -p adapter-persia) is linked
# again <n> times with the linker's section shuffle (LLD's --shuffle-sections=.text*=<seed>, given to the last
# rustc alone by `cargo rustc`, so no crate is compiled again but the adapter's own): every function keeps its
# bytes and its alignment (64 bytes for every function the build compiles) and gets another address. For each
# relink the two functions the leaf names are checked to be, instruction for instruction, those of the side's
# unshuffled binary (dis61.pl; the instructions that name a GOT slot or an anonymous constant are left out of
# that comparison: 51 of `top_sorted`'s 2 450, 2 of `advance`'s 248). Each copy into final61/bin is compared with
# its source (since the review of #173; the sums were also checked after the last session). At the end each target
# directory is put back to the unshuffled build (cargo finds its earlier output and links nothing) and the result
# compared with the session's binary.
# Also here: the adapter built alone as built (no RUSTFLAGS), old's from §9.10's fifth session (final58/bin/p,
# checked by SHA-256) and the head's built now, at 4f00e71.
#   old   196c6b1  worktree t49-base, target-align-base        head  4f00e71  the main checkout, target-align-head
# With a third argument the relinks start at that seed (the ones before it are kept; one past <n> relinks nothing
# and only links back, checks and writes SHA256SUMS-shuf over every relink there is).
# Run three times: `4f00e71 12` before the first session; `4f00e71 48` before the second, which linked seeds 13
# to 48 of each side (72 relinks; for seeds 1 to 12 cargo found the first run's outputs up to date, linked nothing
# and put them back, so those 24 files are the first run's) and then stopped at its last step, on a check
# that wanted the head's as-built adapter built again when it was up to date; that check corrected (the stamp is
# made once, and an adapter already copied must be the one cargo has; the stamp the second run had made again
# was put back to the first run's time, 17:52:05, by hand with `touch -d`), `4f00e71 48 49` to finish. The first
# run printed the 26 checksums themselves (through tee); since then they go to SHA256SUMS-shuf and their number
# is printed. After the runs, from the batch's review: the reference disassembly's status is looked at.
# Usage: systemd-inhibit --what=idle:sleep shuf61.sh <head sha7> <n> [first seed]
# Corrected after its runs, from the review of #173 (2026-12-08): each copy (relinks, as-built adapters) is checked
# with cmp, the write of SHA256SUMS-shuf is checked and its count must be 2 x <n> + 2 (it was only printed). The
# committed outputs (SHA256SUMS-shuf, functions.tsv) are unchanged.
# Corrected again, from the second review of #173 (2026-12-09): a negative check ("cmp -s A B && fail": the two
# must differ) passed when a file was missing (cmp exits 2); same() stops then. The committed outputs are unchanged.
set -u
T=/tmp/persia-wave8/t49; O=$T/final61; CG=/tmp/persia-wave8/cg; H=${1:?head sha7}; N=${2:?relinks}; FIRST=${3:-1}
R=/home/tomasito/dev/persia; W=/home/tomasito/dev/persia-wt; AL="-C llvm-args=-align-all-functions=6"
TS='top_sortedINtNtB4_9interrupt13InterruptibleNtNtB6_4view11SegmentViewE'; ADV='8Postings7advance$'
fail() { echo "STOP: $*"; exit 1; }
same() { cmp -s "$1" "$2"; case $? in 0) return 0;; 1) return 1;; *) fail "cannot compare $1 with $2";; esac; }  # a missing file stops it
case $N in [1-9]|[1-9][0-9]) ;; *) fail "relinks: 1 to 99, not '$N'";; esac
case $FIRST in [1-9]|[1-9][0-9]) ;; *) fail "first seed: 1 to 99, not '$FIRST'";; esac
[ $FIRST -le $((N + 1)) ] || fail "first seed $FIRST is past $N"
[ "$(git -C $R rev-parse --short=7 HEAD)" = $H ] || fail "head is $(git -C $R rev-parse HEAD)"
git -C $R diff --quiet HEAD -- crates benches Cargo.toml Cargo.lock || fail "head's code differs from $H"
[ "$(git -C $W/t49-base rev-parse --short=7 HEAD)" = 196c6b1 ] || fail "old worktree"
git -C $W/t49-base diff --quiet HEAD -- crates benches Cargo.toml Cargo.lock || fail "old's code differs"
(cd $O/bin && sha256sum -c --quiet $O/SHA256SUMS) || fail "binaries changed"
mkdir -p $O/bin/shuf $O/shuf; [ $FIRST = 1 ] && : > $O/shuf/functions.tsv
link() { # side, seed (0: no shuffle)
  case $1 in old) d=$W/t49-base; t=$T/target-align-base;; head) d=$R; t=$T/target-align-head;; esac
  if [ $2 = 0 ]; then (cd $d && RUSTFLAGS="$AL" CARGO_TARGET_DIR=$t $CG cargo build --release --manifest-path benches/compare/Cargo.toml -p adapter-persia) > $O/shuf/link-$1-$2.log 2>&1 || fail "link $1 $2"
  else (cd $d && RUSTFLAGS="$AL" CARGO_TARGET_DIR=$t $CG cargo rustc --release --manifest-path benches/compare/Cargo.toml -p adapter-persia --bin adapter-persia -- -C "link-arg=-Wl,--shuffle-sections=.text*=$2") > $O/shuf/link-$1-$2.log 2>&1 || fail "link $1 $2"; fi
  [ "$(grep -c '^ *Compiling ' $O/shuf/link-$1-$2.log)" -le 1 ] || fail "link $1 $2 compiled more than the adapter"
}
for side in old head; do
  for f in ts adv; do [ $f = ts ] && re="$TS" || re="$ADV"; $T/scripts/dis61.pl $O/bin/$side/adapter-persia-aligned "$re" > $O/shuf/tmp.dis || fail "dis $side $f"; cut -f1,3 $O/shuf/tmp.dis > $O/shuf/ref-$side-$f.dis; done
  s=$FIRST; while [ $s -le $N ]; do
    link $side $s; b=$O/bin/shuf/adapter-persia-$side-s$s; src=$T/target-align-$( [ $side = old ] && echo base || echo head )/release/adapter-persia
    cp $src $b && cmp -s $src $b || fail "copy $side seed $s"
    same $b $O/bin/$side/adapter-persia-aligned && fail "$side seed $s: the shuffle changed nothing"
    for f in ts adv; do [ $f = ts ] && re="$TS" || re="$ADV"
      $T/scripts/dis61.pl $b "$re" > $O/shuf/tmp.dis || fail "dis $side $s $f"
      cut -f1,3 $O/shuf/tmp.dis | grep -v '_DYNAMIC\|anon\.' | cmp -s - $O/shuf/ref-$side-$f.nogot 2>/dev/null || {
        grep -v '_DYNAMIC\|anon\.' $O/shuf/ref-$side-$f.dis > $O/shuf/ref-$side-$f.nogot
        cut -f1,3 $O/shuf/tmp.dis | grep -v '_DYNAMIC\|anon\.' | cmp -s - $O/shuf/ref-$side-$f.nogot || fail "$side seed $s: $f is not the unshuffled function"; }
      printf '%s\t%s\t%s\t%s\n' $side $s $f "$(head -1 $O/shuf/tmp.dis | cut -f2)" >> $O/shuf/functions.tsv
    done
    s=$((s+1))
  done
  link $side 0
  cmp -s $T/target-align-$( [ $side = old ] && echo base || echo head )/release/adapter-persia $O/bin/$side/adapter-persia-aligned || fail "$side: linked back, not the session's binary"
done
rm -f $O/shuf/tmp.dis
echo "== as built, alone $(date -Is)"
(cd $T/final58/bin && grep ' p/adapter-persia-old$' $T/final58/SHA256SUMS-p | sha256sum -c --quiet) || fail "old's as-built adapter changed"
cp $T/final58/bin/p/adapter-persia-old $O/bin/old/adapter-persia-alone && cmp -s $T/final58/bin/p/adapter-persia-old $O/bin/old/adapter-persia-alone || fail "copy old as built"
[ -e $O/stamp-alone ] || touch $O/stamp-alone
(cd $R && $CG cargo build --release --manifest-path benches/compare/Cargo.toml -p adapter-persia) > $O/build-head-adapter-alone.log 2>&1 || fail "head as built"
[ $R/benches/compare/target/release/adapter-persia -nt $O/stamp-alone ] || fail "head as built: not built in this session"
if [ -e $O/bin/head/adapter-persia-alone ]; then cmp -s $R/benches/compare/target/release/adapter-persia $O/bin/head/adapter-persia-alone || fail "head as built: not the adapter copied before"
else cp $R/benches/compare/target/release/adapter-persia $O/bin/head/adapter-persia-alone && cmp -s $R/benches/compare/target/release/adapter-persia $O/bin/head/adapter-persia-alone || fail "copy head as built"; fi
same $O/bin/old/adapter-persia-alone $O/bin/head/adapter-persia-alone && fail "same as-built adapter"
n=$(ls $O/bin/shuf | wc -l); [ "$n" = $((2 * N)) ] || fail "$n relinks, not $((2 * N))"
[ "$(wc -l < $O/shuf/functions.tsv)" = $((4 * N)) ] || fail "functions.tsv: $(wc -l < $O/shuf/functions.tsv) lines"
(cd $O/bin && sha256sum shuf/* old/adapter-persia-alone head/adapter-persia-alone) > $O/SHA256SUMS-shuf || fail sums
n=$(wc -l < $O/SHA256SUMS-shuf); echo "$n"; [ "$n" = $((2 * N + 2)) ] || fail "SHA256SUMS-shuf: $n lines, not $((2 * N + 2))"
echo "SHUF OK $(date -Is)"
