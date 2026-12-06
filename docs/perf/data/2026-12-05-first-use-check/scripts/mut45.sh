#!/bin/sh
# 15.2.45 mutation check: restore from copies, never git checkout. The no-lock mutant is a race: its test runs 5 times.
set -u
cd /home/tomasito/dev/persia
O=/tmp/persia-wave8/w10/mut45
FS=crates/persia-storage/src/local/fs.rs; FI=crates/persia-storage/src/container/file.rs
cp $FS $O/fs.rs.keep; cp $FI $O/file.rs.keep
restore() { cp $O/fs.rs.keep $FS; cp $O/file.rs.keep $FI; }
mutant() { # name file sed-expression test-args...
  name=$1; file=$2; expr=$3; shift 3
  restore; sed -i "$expr" $file
  keep=$O/$(basename $file).keep
  if cmp -s $file $keep; then echo "$name NOT APPLIED" >> $O/results.txt; return; fi
  fails=0; runs=0
  for i in 1 2 3 4 5; do
    /tmp/persia-wave8/cg cargo test -p persia-storage "$@" > $O/$name-$i.log 2>&1; r=$?
    if grep -qE "^error\[E|^error: could not compile" $O/$name-$i.log; then echo "$name DID NOT COMPILE" >> $O/results.txt; return; fi
    runs=$((runs+1)); [ $r != 0 ] && fails=$((fails+1))
    [ "$name" = m1-no-lock ] || break
  done
  echo "$name: $fails of $runs runs failed" >> $O/results.txt
}
mutant m1-no-lock $FS 's#    let _cursor = CURSOR.lock().unwrap_or_else(PoisonError::into_inner);#    let _cursor = ();#' --lib local::fs::tests::concurrent_appends_each_read_their_own_range
mutant m2-no-truncate $FS 's#        buf.truncate(start);#        // mutant m2#' --lib local::fs
mutant m3-short-limit $FS 's#    let limit = u64::try_from(len)#    let limit = u64::try_from(len.saturating_sub(1))#' --lib local::fs
mutant m4-default-off-by-one $FI 's#            Some(tail) => self.read_exact_at(tail, offset),#            Some(tail) => self.read_exact_at(tail, offset.saturating_add(1)),#' --test container --test container_props --test container_crash
restore
cmp $FS $O/fs.rs.keep && cmp $FI $O/file.rs.keep && echo restored >> $O/results.txt
