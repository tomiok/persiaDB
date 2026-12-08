#!/bin/sh
# 15.2.56: the mutation check of the hit/miss split of BlockCache::get_item. Each line of mutants58.txt is
# id|what|old line|new line (a `|` inside a line written `\|`); the old line must be in cache.rs exactly once. A
# mutant is restored from a copy taken before the first one (never by git). The tests run: the engine's unit tests
# of segment::read (the cache's and the source count's) and tests/read_ahead.rs, with test-hooks.
# Usage: mut58.sh <out dir> [list]   (run 9 gave its list, mutants58-run9.txt)
set -u
R=/home/tomasito/dev/persia; F=$R/crates/persia-engine/src/segment/read/cache.rs; CG=/tmp/persia-wave8/cg
S=/tmp/persia-wave8/t49/scripts; O=${1:?out dir}; mkdir -p $O; cp $F $O/cache.rs.orig
git -C $R diff --quiet HEAD -- $F || { echo "STOP: cache.rs differs from HEAD"; exit 1; }  # runs 7 and 8 checked the whole tree; at run 9 the documentation was uncommitted
run() { (cd $R && $CG cargo test -q -p persia-engine --features test-hooks --lib -- segment::read:: 2>&1; $CG cargo test -q -p persia-engine --features test-hooks --test read_ahead 2>&1); }
sed 's/\\|/\x01/g' ${2:-$S/mutants58.txt} | while IFS='|' read id what old new; do
  old=$(printf '%s' "$old" | tr '\001' '|'); new=$(printf '%s' "$new" | tr '\001' '|')
  n=$(grep -cxF -- "$old" $F)
  if [ "$n" != 1 ]; then echo "$id	NOT APPLIED ($n matches)	$what" | tee -a $O/results.txt; continue; fi
  awk -v old="$old" -v new="$new" '$0 == old { print new; next } { print }' $O/cache.rs.orig > $F
  cmp -s $O/cache.rs.orig $F && { echo "$id	NOT APPLIED (no change)	$what" | tee -a $O/results.txt; continue; }
  diff $O/cache.rs.orig $F > $O/$id.diff
  run > $O/$id.log; 
  if grep -qE 'error(\[E[0-9]+\])?:' $O/$id.log && ! grep -q 'test result' $O/$id.log; then v="DID NOT COMPILE"
  elif grep -qE 'FAILED|panicked' $O/$id.log; then v="killed by $(grep -E '^test .* FAILED|^---- .* stdout' $O/$id.log | sed -E 's/^---- (.*) stdout ----/\1/; s/^test (.*) \.\.\. FAILED/\1/' | sort -u | head -4 | tr '\n' ' ')"
  else v="SURVIVED"; fi
  echo "$id	$v	$what" | tee -a $O/results.txt
  cp $O/cache.rs.orig $F
done
cp $O/cache.rs.orig $F; cmp $O/cache.rs.orig $F && echo "restored: cmp silent" | tee -a $O/results.txt
(cd $R && git status --short | grep -v '^?? .zed' ; true)
