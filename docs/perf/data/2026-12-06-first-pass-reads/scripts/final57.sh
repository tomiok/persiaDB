#!/bin/sh
# 15.2.56, the final A/B on an idle machine, one session, under one sleep inhibitor:
#   1. the comparison harness, two eligible runs per side, alternating old (196c6b1, before #169), main (19ed142)
#      and head; a run that stops as disturbed is run again (up to 4 tries);
#   2. the finding's driver, old against head: the cold open and first query (t49p's protocol), the cold pass
#      (t49q's), the warm `sorted` rounds as built and with every function aligned;
#   3. criterion's read_only/reopen_13_segments: old, main, head, twice, as built; old, head, head, old, aligned.
# The binaries are build-final57.sh's, checked by SHA-256. The profiling state is read back before and after every
# run and must be performance / 1 / 1. Usage: systemd-inhibit --what=idle:sleep final57.sh
set -u
T=/tmp/persia-wave8/t49; O=$T/final57; B=$O/bin; S=$T/scripts; W=/home/tomasito/dev/persia-wt
P=/home/tomasito/dev/persia-wt/perf-batch1/benches/compare
fail() { echo "STOP: $*"; exit 1; }
say() { echo "$(date -Is) $*"; }
(cd $B && sha256sum -c --quiet $O/SHA256SUMS) || fail "binaries changed"
wt() { case $1 in old) echo $W/t49-base;; main) echo $W/t57-main;; head) echo $W/t49-head;; esac; }
harness() { # side n
  side=$1; n=$2; RES=$P/results-15.2.56-final-$side-$n; try=0
  while [ $try -lt 4 ]; do
    try=$((try+1)); rm -rf $RES; mkdir -p $RES
    $S/state49.sh "before final harness $side $n try $try" > /dev/null || fail state
    say "harness $side $n try $try start"
    (cd $(wt $side)/benches/compare && $B/$side/compare run --tier 200k --engines persia,tantivy --data $P/data/msmarco \
      --work $P/data/work --results $RES --quiet-wait 1800 --persia-cli $B/$side/persia) > $O/harness-$side-$n-try$try.log 2>&1
    rc=$?
    $S/state49.sh "after final harness $side $n try $try" > /dev/null || fail state
    j=$(ls $RES/*.json 2>/dev/null | head -1)
    say "harness $side $n try $try exit $rc discards $(grep -c '^discarding' $O/harness-$side-$n-try$try.log) $(basename "${j:-none}")"
    [ $rc = 0 ] && [ -n "$j" ] && return 0
  done
  fail "harness $side $n: 4 tries"
}
say "final57 start"
for n in 1 2; do for side in old main head; do harness $side $n; done; done
say "driver"
$S/run49.sh t58p 15 5 base-rw base-ro head-rw head-ro || fail t58p
$S/run49.sh t58q 7 3 base-rw-pass head-rw-pass base-ro-pass head-ro-pass || fail t58q
$S/sorted49.sh t58s 20 base head || fail t58s
$S/sorted49.sh t58t 20 abase ahead4 || fail t58t
say "criterion"
export CRITERION_HOME=$T/crit-final57; [ -e $CRITERION_HOME ] && fail "$CRITERION_HOME exists"
k=0; for side in old main head old main head; do k=$((k+1))
  $S/state49.sh "before final reopen $side $k" > /dev/null || fail state
  $B/$side/read_only --bench 'read_only/reopen_13_segments$' --save-baseline f$k-$side --noplot > $O/reopen-$k-$side.log 2>&1 || fail "reopen $side"
  $S/state49.sh "after final reopen $side $k" > /dev/null || fail state
done
k=0; for side in old head head old; do k=$((k+1))
  $S/state49.sh "before final reopen aligned $side $k" > /dev/null || fail state
  $B/$side/read_only-aligned --bench 'read_only/reopen_13_segments$' --save-baseline a$k-$side --noplot > $O/reopen-aligned-$k-$side.log 2>&1 || fail "reopen aligned $side"
  $S/state49.sh "after final reopen aligned $side $k" > /dev/null || fail state
done
d=$CRITERION_HOME/read_only/reopen_13_segments
{ printf 'as built (us):'; for s in f1-old f2-main f3-head f4-old f5-main f6-head; do printf ' %s %.3f' $s "$(jq -r '.median.point_estimate / 1000' $d/$s/estimates.json)"; done; echo
  printf 'aligned (us):'; for s in a1-old a2-head a3-head a4-old; do printf ' %s %.3f' $s "$(jq -r '.median.point_estimate / 1000' $d/$s/estimates.json)"; done; echo; } | tee $O/reopen-table.txt
(cd $P && sha256sum results-15.2.56-final-*/*.json) > $O/results.sha256
say "final57 done"
