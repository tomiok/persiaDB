#!/bin/sh
set -u
R=/home/tomasito/dev/persia; O=/tmp/persia-wave8/t34/out; CG=/tmp/persia-wave8/cg
cd $R || exit 1
echo "mutate-d start $(date -Is) $(git rev-parse --short HEAD); dirty: $(git status --porcelain crates | wc -l)"
# D1: the unpacked value shifted by one bit
sed -i 's/\*value = low_u32((pair >> shift) \& mask);/*value = low_u32((pair >> shift.wrapping_add(1)) \& mask);/' crates/persia-format/src/bitpack.rs
$CG cargo test -p persia-format --lib bitpack > $O/mut-d1.log 2>&1; echo "d1-shift-off-by-one: changed $(git status --porcelain crates | wc -l); exit $?; failed: $(grep -E '^test .* FAILED$' $O/mut-d1.log | sed 's/ \.\.\. FAILED//; s/^test //' | tr '\n' ' ')"
git checkout -- crates
# D2: the max_tf check removed
sed -i 's/if largest.checked_add(1).is_none_or(|t| t > ext.max_tf) {/if largest.checked_add(1).is_none() {/' crates/persia-engine/src/segment/read/postings.rs
$CG cargo test -p persia-engine --test segment -- sections > $O/mut-d2.log 2>&1; echo "d2-no-max-tf-check: changed $(git status --porcelain crates | wc -l); exit $?; failed: $(grep -E '^test .* FAILED$' $O/mut-d2.log | sed 's/ \.\.\. FAILED//; s/^test //' | tr '\n' ' ')"
git checkout -- crates
echo "mutate-d done $(date -Is); dirty: $(git status --porcelain crates | wc -l)"
