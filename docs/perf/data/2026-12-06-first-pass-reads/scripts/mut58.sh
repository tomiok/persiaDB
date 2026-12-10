#!/bin/sh
# 15.2.56: the mutation check of the hit/miss split of BlockCache::get_item. Each line of mutants58.txt is
# id|what|old line|new line (a `|` inside a line written `\|`); the old line must be in cache.rs exactly once. A
# mutant is restored from a copy taken before the first one (never by git). The tests run: the engine's unit tests
# of segment::read (the cache's and the source count's) and tests/read_ahead.rs, with test-hooks.
# Usage: mut58.sh <out dir> [list]   (run 9 gave its list, mutants58-run9.txt)
# Corrected after the runs, from the last review round of #172 (2026-12-08); no mutant was run again with it, and
# the recorded logs of runs 7 to 9, replayed through a stub of cargo, give their results.txt again byte for byte.
# Before: (1) the two cargo runs wrote one log and the verdict was read from it, so a mutant that did not compile
# in one run while the other ran its tests and passed read SURVIVED (runs 7 to 9: every verdict is "killed by" a
# named test but run 7's two survivors, which run 8 killed, and no log of theirs holds "could not compile");
# (2) `read` had no -r and the two lines went to awk by -v, so a backslash in a mutant's line other than `\|` was
# dropped or expanded (the lists of runs 7 to 9 hold none).
# Now each cargo run has its own log (<id>.lib.log, <id>.read_ahead.log) and its own exit status, and a run is
#   a pass        exit 0 with "test result: ok" and no failed result;
#   a failure     a non-zero exit with "test result: FAILED" or cargo's "error: test failed" (a test binary that
#                 died is one, with no test to name);
#   no compile    a non-zero exit with cargo's "error: could not compile ... due to N previous error(s)";
#   anything else unknown: the mutant reads UNDECIDED, the others still run, and the script ends non-zero.
# SURVIVED needs two passes. One run that does not compile is said in the verdict ("DID NOT COMPILE (lib;
# read_ahead passed)", "killed by ... (lib DID NOT COMPILE)"). Other changes with it: a passing run whose log
# holds "panicked" (a thread that is no test's) no longer reads as a kill; a line is compared as text, not as a
# number, when it is replaced; a list that cannot be read, a copy of cache.rs that cannot be made, or a loop that
# dies stop the script with a non-zero status, and so do, at the end, a mutant that is NOT APPLIED (its line found
# no or several times, an id that is not letters, digits, _ . -) and a cache.rs that is not restored; cache.rs is
# compared with HEAD before the copy is taken, so that a second run cannot copy a mutant; a list's
# last line counts without its newline; the result lines are written by printf, so a backslash in a description
# stays as it is.
# Corrected after its runs, from the review of #173 (2026-12-08): the list goes through sed into <out>/list.split,
# its status checked, before the loop reads it (a failing sed read as an empty list); a line that tee cannot write
# to results.txt ends the script non-zero with its own STOP line. Replayed through a stub of cargo, runs 7 to 9 give
# their results.txt again byte for byte.
# Corrected again, from the second review of #173 (2026-12-09): a comment cut short (wf's) finished; no code changed.
# Corrected again, from vortex-v2's review of #173 (2026-12-09): a `\|` in the description (`what`) is turned back
# into `|` after the split, as in the two lines (it stayed \x01). No list of runs 7 to 9 holds one in a description;
# their replay gives their results.txt again byte for byte.
set -u
R=/home/tomasito/dev/persia; F=$R/crates/persia-engine/src/segment/read/cache.rs; CG=/tmp/persia-wave8/cg
S=/tmp/persia-wave8/t49/scripts; O=${1:?out dir}; L=${2:-$S/mutants58.txt}
[ -r "$L" ] || { echo "STOP: no list $L"; exit 1; }
git -C $R diff --quiet HEAD -- $F || { echo "STOP: cache.rs differs from HEAD"; exit 1; }  # runs 7 and 8 checked the whole tree; at run 9 the documentation was uncommitted
mkdir -p $O && cp $F $O/cache.rs.orig && cmp -s $F $O/cache.rs.orig || { echo "STOP: no copy of cache.rs in $O"; exit 1; }
rm -f $O/undecided $O/loop-done
run() { # id: the two cargo runs, each with its own log and exit status
  (cd $R && $CG cargo test -q -p persia-engine --features test-hooks --lib -- segment::read::) > $O/$1.lib.log 2>&1 < /dev/null; echo $? > $O/$1.lib.rc
  (cd $R && $CG cargo test -q -p persia-engine --features test-hooks --test read_ahead) > $O/$1.read_ahead.log 2>&1 < /dev/null; echo $? > $O/$1.read_ahead.rc
}
state() { # log, exit status: pass, fail (a test failed or the test binary died), nocompile, or unknown
  if [ "$2" = 0 ]; then
    if grep -q 'test result: ok' $1 && ! grep -qE 'test result: FAILED|^error: could not compile' $1; then echo pass; else echo unknown; fi
  elif grep -qE '^error: could not compile .* due to [0-9]+ previous error' $1; then echo nocompile
  elif grep -q '^error: could not compile' $1; then echo unknown
  elif grep -qE 'test result: FAILED|^error: test failed' $1; then echo fail
  else echo unknown; fi
}
out() { printf '%s\t%s\t%s\n' "$1" "$2" "$3" | tee -a $O/results.txt || { wf=1; return 1; }; }  # wf: the loop's write-failure flag; the loop runs in a subshell that exits with it, and the parent sets WF from that status
sed 's/\\|/\x01/g' "$L" > $O/list.split || { echo "STOP: the list $L cannot be read into $O/list.split"; exit 1; }
WF=0; ( wf=0; while IFS='|' read -r id what old new || [ -n "$id" ]; do
  old=$(printf '%s' "$old" | tr '\001' '|'); new=$(printf '%s' "$new" | tr '\001' '|'); what=$(printf '%s' "$what" | tr '\001' '|')
  [ -n "$id$what$old$new" ] || continue   # an empty line
  case $id in ""|*[!A-Za-z0-9_.-]*) out "$id" "NOT APPLIED (an id is letters, digits, _ . -)" "$what"; touch $O/undecided; continue;; esac
  n=$(grep -cxF -- "$old" $F)
  if [ "$n" != 1 ]; then out "$id" "NOT APPLIED ($n matches)" "$what"; touch $O/undecided; continue; fi
  OLD="$old" NEW="$new" awk '($0 "") == (ENVIRON["OLD"] "") { print ENVIRON["NEW"]; next } { print }' $O/cache.rs.orig > $F
  cmp -s $O/cache.rs.orig $F && { out "$id" "NOT APPLIED (no change)" "$what"; touch $O/undecided; continue; }
  diff $O/cache.rs.orig $F > $O/$id.diff
  run "$id"
  a=$(state $O/$id.lib.log "$(cat $O/$id.lib.rc)"); b=$(state $O/$id.read_ahead.log "$(cat $O/$id.read_ahead.rc)")
  killers=$(grep -hE '^test .* FAILED|^---- .* stdout' $O/$id.lib.log $O/$id.read_ahead.log | sed -E 's/^---- (.*) stdout ----/\1/; s/^test (.*) \.\.\. FAILED/\1/' | sort -u | head -4 | tr '\n' ' ')
  [ -n "$killers" ] || killers="no named test (the test binary died) "
  case $a,$b in
    *unknown*) v="UNDECIDED (lib: $a, exit $(cat $O/$id.lib.rc); read_ahead: $b, exit $(cat $O/$id.read_ahead.rc))"; touch $O/undecided;;
    nocompile,nocompile) v="DID NOT COMPILE";;
    fail,nocompile) v="killed by $killers(read_ahead DID NOT COMPILE)";;
    nocompile,fail) v="killed by $killers(lib DID NOT COMPILE)";;
    pass,nocompile) v="DID NOT COMPILE (read_ahead; lib passed)";;
    nocompile,pass) v="DID NOT COMPILE (lib; read_ahead passed)";;
    pass,pass) v="SURVIVED";;
    *) v="killed by $killers";;
  esac
  out "$id" "$v" "$what"
  cp $O/cache.rs.orig $F
done < $O/list.split; touch $O/loop-done; exit $wf ) || WF=1
cp $O/cache.rs.orig $F && cmp -s $O/cache.rs.orig $F || { echo "STOP: cache.rs is not restored (the copy is $O/cache.rs.orig)"; exit 1; }
echo "restored: cmp silent" | tee -a $O/results.txt || WF=1
(cd $R && git status --short | grep -v '^?? .zed' ; true)
[ -e $O/loop-done ] || { echo "STOP: the loop over the list did not reach its end (see $O/results.txt)"; exit 1; }
[ "$WF" = 0 ] || { echo "STOP: a line could not be written to $O/results.txt (every line went to stdout above)"; exit 1; }
[ ! -e $O/undecided ] || { echo "STOP: a mutant is UNDECIDED or NOT APPLIED (see $O/results.txt)"; exit 1; }
