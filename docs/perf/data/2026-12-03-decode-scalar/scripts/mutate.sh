#!/bin/bash
# 15.2.35 mutation checks: break the code on purpose, run the targeted tests, restore the exact bytes from copies.
set -u
cd /home/tomasito/dev/persia; T=/tmp/persia-wave8/t35; O=$T/out/mutations; CG=/tmp/persia-wave8/cg
D=crates/persia-format/src/delta.rs; P=crates/persia-engine/src/segment/read/postings.rs
mut() { # name file perl-expr kind
  local name=$1 f=$2 expr=$3 kind=$4 orig=$T/$(basename $2).orig
  perl -0pi -e "$expr" $f
  if cmp -s $f $orig; then echo "$name: NOT APPLIED"; return; fi
  if [ $kind = format ]; then
    $CG cargo test -p persia-format --lib --test postings_corruption --test postings_props --no-fail-fast > $O/$name.log 2>&1
  else
    $CG cargo test -p persia-engine --test segment --test block_path --no-fail-fast > $O/$name.log 2>&1
  fi
  echo "$name: exit $?; failed: $(grep -E '^test .* FAILED$' $O/$name.log | sed 's/ \.\.\. FAILED//; s/^test //' | tr '\n' ' ')"
  cp $orig $f; cmp -s $f $orig && echo "  restored" || echo "  RESTORE FAILED"
}
echo "mutate start $(date -Is) $(git rev-parse --short HEAD)"
mut m1-always-unchecked $D 's/if reach <= 1 << u32::BITS =>/if reach <= u64::MAX =>/' format
mut m2-width-ignored $D 's/1_u64\.checked_shl\(u32::from\(bits\)\)/1_u64.checked_shl(0)/' format
mut m3-bound-off-by-span $D 's/\.and_then\(\|span\| span\.checked_add\(next\)\)/.and_then(|span| span.checked_add(next.saturating_sub(128)))/' format
mut m4-freq-check-off-by-one $P 's/over \|= \*tf >= ext\.max_tf;/over |= *tf > ext.max_tf;/' engine
mut m5-freq-check-gone $P 's/over \|= \*tf >= ext\.max_tf;/over |= false \&\& *tf >= ext.max_tf;/' engine
echo "mutate done $(date -Is) dirty-vs-copies: $(cmp -s $D $T/delta.rs.orig && cmp -s $P $T/postings.rs.orig && echo clean || echo DIRTY)"
