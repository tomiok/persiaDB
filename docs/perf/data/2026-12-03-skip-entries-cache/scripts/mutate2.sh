#!/bin/sh
# 15.2.38 mutation checks: each mutant is one sed on a copy-verified source, its targeted tests run, the exact bytes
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
: > $M/summary.txt  # the range review's re-run (the first run: summary-before-review.txt)
run m1-eager-error $P 's/                return if j <= k { Err(err) } else { Ok(true) };/                return Err(err);/' --test segment sections::
run m2-first-of-run-only $P 's/            if let Err(err) = self.check_entry(j, at, \&e) {/            if i == 0 \&\& let Err(err) = self.check_entry(j, at, \&e) {/' --test segment sections::
run m3-run-unchecked $P 's/            if let Err(err) = self.check_entry(j, at, \&e) {/            if let Err(err) = Ok::<(), ReadError>(()) {/' --test segment sections::
run m4-keyword-norm-check-gone $P 's/            if self.keyword \&\& p.norm != 0 {/            if false \&\& self.keyword \&\& p.norm != 0 {/' --test segment sections::
run m5-positions-growth-gone $P 's/                let positions_grow = info.positions.is_none() || e.positions_off > p.positions_off;/                let positions_grow = true;/' --test segment sections::
run m6-first-entry-check-gone $P 's/                    return bad("the first skip entry.s offsets differ from the term info.s");/                    // m6/' --test segment sections::
run m7-norm-order-gone $P 's/                && (b.tf >= a.tf || b.norm >= a.norm)/                && (b.tf >= a.tf)/' --test segment sections::
cmp $P $M/postings.rs.orig && cmp $C $M/cache.rs.orig && echo "sources restored"
