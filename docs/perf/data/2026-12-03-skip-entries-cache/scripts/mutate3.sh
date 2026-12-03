#!/bin/sh
# 15.2.38 mutation checks (m6, m7 again: their first seds did not apply or did not compile): each mutant is one sed on a copy-verified source, its targeted tests run, the exact bytes
# restored (cmp against the copy taken before). Usage: mutate.sh
set -u
R=/home/tomasito/dev/persia; T=/tmp/persia-wave8/t38; M=$T/mut; CG=/tmp/persia-wave8/cg
P=$R/crates/persia-engine/src/segment/read/postings.rs; C=$R/crates/persia-engine/src/segment/read/cache.rs
cp $P $M/postings.rs.orig; cp $C $M/cache.rs.orig
run() { # name file sed-expr test-args...
  name=$1; file=$2; expr=$3; shift 3
  sed -i "$expr" $file
  if cmp -s $file $M/$(basename $file).orig; then echo "$name: SED DID NOT APPLY" | tee -a $M/summary.txt; return; fi
  (cd $R && timeout 900 $CG cargo test -p persia-engine "$@" > $M/$name.log 2>&1); s=$?
  cp $M/$(basename $file).orig $file; cmp -s $file $M/$(basename $file).orig || { echo "RESTORE FAILED $name"; exit 9; }
  failed=$(grep -E "^test .* FAILED$|panicked at" $M/$name.log | grep "^test" | sed 's/^test //; s/ \.\.\. FAILED//' | tr '\n' ' ')
  echo "$name: exit $s; failed: ${failed:-none}" | tee -a $M/summary.txt
}
run m6-first-entry-check-gone $P 's|return bad("the first skip entry.s offsets differ from the term info.s");|{}|' --test segment sections::
run m7-norm-order-gone $P 's/ || b.norm >= a.norm)/)/' --test segment sections::
cmp $P $M/postings.rs.orig && cmp $C $M/cache.rs.orig && echo "sources restored"
