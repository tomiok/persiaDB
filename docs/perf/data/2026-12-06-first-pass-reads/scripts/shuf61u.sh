#!/bin/sh
# 15.2.56, cycles by line (measurement only): the population the builds in the linker's order belong to. The
# adapter of a side built for its package alone, as built (no alignment, no RUSTFLAGS: the `alone` builds of
# shuf61.sh), linked again <n> times with LLD's --shuffle-sections=.text*=<seed>, as shuf61.sh does for the
# aligned adapters. Sides: old (196c6b1, worktree t49-base, target-base-p: its output is final61/bin/old/
# adapter-persia-alone, checked) and main (7c24d48, worktree t57-main, target-main-p, seeded from target-main, a
# build of the same commit; its unshuffled output is built here and kept as final61/bin/main/adapter-persia-alone).
# For each relink `top_sorted` and `Postings::advance` are compared with the side's unshuffled binary (GOT slots and
# anonymous constants by kind). At the end the target directory is put back to the unshuffled build and compared.
# Taken after the third review of the text asked whether builds in the linker's order sit inside their own
# shuffled population. The side head (4f00e71's engine code, the main checkout on the PR's branch, its compare
# workspace's own target directory, whose output is final61/bin/head/adapter-persia-alone) was added afterwards for
# the maintainer's step E (b).
# Usage: systemd-inhibit --what=idle:sleep shuf61u.sh <side> <n>
# Corrected after its runs, from the second review of #173 (2026-12-09): the side head relinks in a target directory
# of its own, target-head-p, seeded once (cp -a) from the compare workspace's, which it no longer touches; step E (b)
# relinked in that live directory (benches/compare/target) and put it back, checked by cmp as above. A negative check
# ("cmp -s A B && fail") passed when a file was missing (cmp exits 2); same() stops then. Run again in a scratch copy
# (its outputs elsewhere), the corrected script gave the 48 head relinks again byte for byte (SHA256SUMS-shufu-head)
# and the same functions list (committed as shuf/functions-unaligned-head.tsv); the live target was not touched.
set -u
T=/tmp/persia-wave8/t49; O=$T/final61; CG=/tmp/persia-wave8/cg; SIDE=${1:?side}; N=${2:?relinks}
W=/home/tomasito/dev/persia-wt
TS='top_sortedINtNtB4_9interrupt13InterruptibleNtNtB6_4view11SegmentViewE'; ADV='8Postings7advance$'
fail() { echo "STOP: $*"; exit 1; }
same() { cmp -s "$1" "$2"; case $? in 0) return 0;; 1) return 1;; *) fail "cannot compare $1 with $2";; esac; }  # a missing file stops it
case $N in [1-9]|[1-9][0-9]) ;; *) fail "relinks: 1 to 99, not '$N'";; esac
case $SIDE in
  old) d=$W/t49-base; c=196c6b1; t=$T/target-base-p;;
  main) d=$W/t57-main; c=7c24d48; t=$T/target-main-p;;
  head) d=/home/tomasito/dev/persia; c=; t=$T/target-head-p;;
  *) fail "side $SIDE";;
esac
if [ $SIDE = head ]; then
  git -C $d diff --quiet 4f00e71 -- crates benches Cargo.toml Cargo.lock || fail "head's code is not 4f00e71's"
  [ -d $t ] || { cp -a $d/benches/compare/target $t || fail "seed $t"; }
else
  [ "$(git -C $d rev-parse --short=7 HEAD)" = $c ] || fail "$SIDE worktree"
  git -C $d diff --quiet HEAD -- crates benches Cargo.toml Cargo.lock || fail "$SIDE's code differs"
fi
ref=$O/bin/$SIDE/adapter-persia-alone
link() { # seed (0: no shuffle)
  if [ $1 = 0 ]; then (cd $d && CARGO_TARGET_DIR=$t $CG cargo build --release --manifest-path benches/compare/Cargo.toml -p adapter-persia) > $O/shufu/link-$SIDE-0.log 2>&1 || fail "link $SIDE 0"
  else (cd $d && CARGO_TARGET_DIR=$t $CG cargo rustc --release --manifest-path benches/compare/Cargo.toml -p adapter-persia --bin adapter-persia -- -C "link-arg=-Wl,--shuffle-sections=.text*=$1") > $O/shufu/link-$SIDE-$1.log 2>&1 || fail "link $SIDE $1"; fi
}
mkdir -p $O/shufu $O/bin/shufu $O/bin/$SIDE
if [ $SIDE = main ]; then
  [ -d $t ] || { cp -a $T/target-main $t || fail "seed $t"; }
  if [ ! -e $ref ]; then
    touch $O/shufu/stamp-main
    link 0
    [ $t/release/adapter-persia -nt $O/shufu/stamp-main ] || fail "main as built: not built"
    cp $t/release/adapter-persia $ref && cmp -s $t/release/adapter-persia $ref || fail "copy main as built"
    same $ref $T/final58/bin/main/adapter-persia && fail "main alone is the workspace build"
  fi
fi
link 0
cmp -s $t/release/adapter-persia $ref || fail "$SIDE: the target directory does not hold $ref"
norm() { cut -f1,3 | sed -E 's/# <(_DYNAMIC|anon\.)[^>]*>/# <\1>/'; }
for f in ts adv; do [ $f = ts ] && re="$TS" || re="$ADV"
  $T/scripts/dis61.pl $ref "$re" > $O/shufu/tmp-$SIDE.dis || fail "dis $SIDE $f"
  norm < $O/shufu/tmp-$SIDE.dis > $O/shufu/ref-$SIDE-$f.dis; [ -s $O/shufu/ref-$SIDE-$f.dis ] || fail "dis $SIDE $f (empty)"
done
: > $O/shufu/functions-$SIDE.tsv
echo "== relinks $SIDE $(date -Is)"
s=1; while [ $s -le $N ]; do
  link $s
  [ "$(grep -c '^ *Compiling ' $O/shufu/link-$SIDE-$s.log)" -le 1 ] || fail "link $SIDE $s compiled more than the adapter"
  b=$O/bin/shufu/adapter-persia-$SIDE-u$s
  cp $t/release/adapter-persia $b && cmp -s $t/release/adapter-persia $b || fail "copy $SIDE $s"
  same $b $ref && fail "$SIDE seed $s: the shuffle changed nothing"
  for f in ts adv; do [ $f = ts ] && re="$TS" || re="$ADV"
    $T/scripts/dis61.pl $b "$re" > $O/shufu/tmp-$SIDE.dis || fail "dis $SIDE $s $f"
    norm < $O/shufu/tmp-$SIDE.dis | cmp -s - $O/shufu/ref-$SIDE-$f.dis || fail "$SIDE seed $s: $f is not the unshuffled function"
    printf '%s\t%s\t%s\t%s\n' $SIDE $s $f "$(head -1 $O/shufu/tmp-$SIDE.dis | cut -f2)" >> $O/shufu/functions-$SIDE.tsv
  done
  s=$((s+1))
done
rm -f $O/shufu/tmp-$SIDE.dis
link 0
cmp -s $t/release/adapter-persia $ref || fail "$SIDE: put back, not $ref"
[ "$(ls $O/bin/shufu | grep -c "adapter-persia-$SIDE-u")" = $N ] || fail "relinks of $SIDE: not $N"
echo "SHUFU OK $SIDE $(date -Is) ($N relinks)"
