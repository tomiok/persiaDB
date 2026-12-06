#!/bin/sh
# 15.2.45 review fix-up: mutation check of the pread version (sys.rs). Restore from a copy, never git checkout.
# Mutants that would make `set_len` cover unwritten bytes are not run (undefined behaviour, not a test question).
set -u
cd /home/tomasito/dev/persia
O=/tmp/persia-wave8/w10/mut45b; S=crates/persia-storage/src/sys.rs
cp $S $O/sys.rs.keep
mutant() { # name sed-expression
  cp $O/sys.rs.keep $S; sed -i "$2" $S
  if cmp -s $S $O/sys.rs.keep; then echo "$1 NOT APPLIED" >> $O/results.txt; return; fi
  /tmp/persia-wave8/cg cargo test -p persia-storage --lib --no-run > $O/$1-build.log 2>&1
  if grep -qE "^error\[E|^error: could not compile" $O/$1-build.log; then echo "$1 DID NOT COMPILE" >> $O/results.txt; return; fi
  bin=$(grep -o 'target/debug/deps/persia_storage-[0-9a-f]*' $O/$1-build.log | head -1)
  timeout 120 $bin local::fs > $O/$1.log 2>&1; echo "$1 exit $? (124 = timed out at 120 s), failed: $(grep -c '^test .* FAILED$' $O/$1.log)" >> $O/results.txt
}
mutant m1-no-truncate 's#        buf.truncate(start);#        // mutant m1#'
mutant m2-no-eof-check 's#        if n == 0 {#        if n == usize::MAX {#'
mutant m3-eof-as-invalid 's#            return Err(io::ErrorKind::UnexpectedEof.into());#            return Err(invalid());#'
cp $O/sys.rs.keep $S
cmp $S $O/sys.rs.keep && echo restored >> $O/results.txt
