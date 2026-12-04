#!/bin/sh
# 15.2.39 mutation check of the cache's order (cache.rs at the leaf's commit): each mutant by sed (line-anchored),
# checked to change the file and to compile, then the cache's unit tests; the exact bytes restored after each.
set -u
R=/home/tomasito/dev/persia; F=$R/crates/persia-engine/src/segment/read/cache.rs
T=/tmp/persia-wave8/t39; O=$T/out/mutations; CG=/tmp/persia-wave8/cg
cp $F $T/cache.orig; orig=$(sha256sum < $F)
: > $O/summary.txt
run() {
  name=$1; expr=$2
  cp $T/cache.orig $F; sed -i "$expr" $F
  if cmp -s $F $T/cache.orig; then echo "$name: SED DID NOT APPLY" | tee -a $O/summary.txt; return; fi
  diff $T/cache.orig $F > $O/$name.diff
  cd $R && $CG cargo test -p persia-engine --lib --no-run > $O/$name.build.log 2>&1; b=$?
  if [ $b != 0 ]; then echo "$name: DID NOT COMPILE (exit $b)" | tee -a $O/summary.txt; return; fi
  timeout 300 $CG cargo test -p persia-engine --lib segment::read::cache > $O/$name.test.log 2>&1; s=$?
  failed=$(grep -E '^test .* FAILED$' $O/$name.test.log | sed 's/^test segment::read::cache::tests::\([^ ]*\) .*/\1/' | tr '\n' ' ')
  echo "$name: compiled, test exit $s, failed: ${failed:-none}" | tee -a $O/summary.txt
}
run m1-hit-never-moves '149s/if slot == self.newest {/if slot != NIL {/'
run m2-moved-without-detach '152s/        self.detach(slot);/        \/\/ detach skipped/'
run m3-evicts-the-newest '172s/self.remove(self.oldest)/self.remove(self.newest)/'
run m4-segment-evict-drops-all '483s/let keep = key.segment != segment;/let keep = false;/'
run m5-detach-breaks-a-link '142s/Some(e) => e.older = older,/Some(e) => e.older = newer,/'
run m6-replace-keeps-old-bytes '278s/.*/                \/\/ old bytes kept/'
run m7-walks-every-slot '269s/$/ for s in 0..self.order.slots.len() { self.order.get(s); }/'
cp $T/cache.orig $F
[ "$(sha256sum < $F)" = "$orig" ] && echo "restored: bytes identical" | tee -a $O/summary.txt || echo "RESTORE FAILED" | tee -a $O/summary.txt
