#!/bin/sh
# 15.2.56, the hit/miss split of BlockCache::get_item, measured as finding §9.9 was (final57.sh): one session on an
# idle machine under one sleep inhibitor:
#   1. the comparison harness, two eligible runs per side, alternating old (196c6b1, before #169), main (7c24d48)
#      and head; a run that stops as disturbed is run again (up to 4 tries);
#   2. the finding's driver: old against head, the cold open and first query (t49p's protocol), the cold pass
#      (t49q's); the warm `sorted` rounds as built and with every function aligned, old against head and main
#      against head;
#   3. criterion's read_only/reopen_13_segments: old, main, head, twice, as built; old, head, head, old, aligned;
#   4. criterion's search_suite (the leaf's [T]): the same two orders, as built and aligned.
# The binaries are build-final58.sh's, checked by SHA-256. The profiling state is read back before and after every
# run and must be performance / 1 / 1. Usage: systemd-inhibit --what=idle:sleep final58.sh
set -u
T=/tmp/persia-wave8/t49; O=$T/final58; B=$O/bin; S=$T/scripts; W=/home/tomasito/dev/persia-wt
P=/home/tomasito/dev/persia-wt/perf-batch1/benches/compare
fail() { echo "STOP: $*"; exit 1; }
say() { echo "$(date -Is) $*"; }
(cd $B && sha256sum -c --quiet $O/SHA256SUMS) || fail "binaries changed"
for p in base=old/first_pass abase=old/first_pass-aligned main=main/first_pass amain=main/first_pass-aligned head=head/first_pass ahead5=head/first_pass-aligned; do
  cmp -s $T/bin/first_pass-${p%%=*} $B/${p#*=} || fail "first_pass-${p%%=*} is not $B/${p#*=}"; done
wt() { case $1 in old) echo $W/t49-base;; main) echo $W/t57-main;; head) echo $W/t49-head;; esac; }
want() { case $1 in old) echo 196c6b1;; main) echo 7c24d48;; head) cat $O/head.sha7;; esac; }
for side in old main head; do [ "$(git -C $(wt $side) rev-parse --short=7 HEAD)" = "$(want $side)" ] || fail "worktree of $side"; done
harness() { # side n
  side=$1; n=$2; RES=$P/results-15.2.56-inline-$side-$n; try=0
  while [ $try -lt 4 ]; do
    try=$((try+1)); rm -rf $RES; mkdir -p $RES
    $S/state49.sh "before inline harness $side $n try $try" > /dev/null || fail state
    say "harness $side $n try $try start"
    (cd $(wt $side)/benches/compare && $B/$side/compare run --tier 200k --engines persia,tantivy --data $P/data/msmarco \
      --work $P/data/work --results $RES --quiet-wait 1800 --persia-cli $B/$side/persia) > $O/harness-$side-$n-try$try.log 2>&1
    rc=$?
    $S/state49.sh "after inline harness $side $n try $try" > /dev/null || fail state
    j=$(ls $RES/*.json 2>/dev/null | head -1)
    say "harness $side $n try $try exit $rc discards $(grep -c '^discarding' $O/harness-$side-$n-try$try.log) $(basename "${j:-none}")"
    [ $rc = 0 ] && [ -n "$j" ] && return 0
  done
  fail "harness $side $n: 4 tries"
}
say "final58 start"
for n in 1 2; do for side in old main head; do harness $side $n; done; done
say "driver"
$S/run49.sh t59p 15 5 base-rw base-ro head-rw head-ro || fail t59p
$S/run49.sh t59q 7 3 base-rw-pass head-rw-pass base-ro-pass head-ro-pass || fail t59q
$S/sorted49.sh t59s 20 base head || fail t59s
$S/sorted49.sh t59t 20 abase ahead5 || fail t59t
$S/sorted49.sh t59u 20 main head || fail t59u
$S/sorted49.sh t59v 20 amain ahead5 || fail t59v
say "criterion"
export CRITERION_HOME=$T/crit-final58; [ -e $CRITERION_HOME ] && fail "$CRITERION_HOME exists"
k=0; for side in old main head old main head; do k=$((k+1))
  $S/state49.sh "before inline reopen $side $k" > /dev/null || fail state
  $B/$side/read_only --bench 'read_only/reopen_13_segments$' --save-baseline f$k-$side --noplot > $O/reopen-$k-$side.log 2>&1 || fail "reopen $side"
  $S/state49.sh "after inline reopen $side $k" > /dev/null || fail state
done
k=0; for side in old head head old; do k=$((k+1))
  $S/state49.sh "before inline reopen aligned $side $k" > /dev/null || fail state
  $B/$side/read_only-aligned --bench 'read_only/reopen_13_segments$' --save-baseline a$k-$side --noplot > $O/reopen-aligned-$k-$side.log 2>&1 || fail "reopen aligned $side"
  $S/state49.sh "after inline reopen aligned $side $k" > /dev/null || fail state
done
d=$CRITERION_HOME/read_only/reopen_13_segments
{ printf 'as built (us):'; for s in f1-old f2-main f3-head f4-old f5-main f6-head; do printf ' %s %.3f' $s "$(jq -r '.median.point_estimate / 1000' $d/$s/estimates.json)"; done; echo
  printf 'aligned (us):'; for s in a1-old a2-head a3-head a4-old; do printf ' %s %.3f' $s "$(jq -r '.median.point_estimate / 1000' $d/$s/estimates.json)"; done; echo; } | tee $O/reopen-table.txt
say "criterion search_suite"
k=0; for side in old main head old main head; do k=$((k+1))
  $S/state49.sh "before inline search $side $k" > /dev/null || fail state
  $B/$side/search --bench 'search_suite' --save-baseline s$k-$side --noplot > $O/search-$k-$side.log 2>&1 || fail "search $side"
  $S/state49.sh "after inline search $side $k" > /dev/null || fail state
done
k=0; for side in old head head old; do k=$((k+1))
  $S/state49.sh "before inline search aligned $side $k" > /dev/null || fail state
  $B/$side/search-aligned --bench 'search_suite' --save-baseline sa$k-$side --noplot > $O/search-aligned-$k-$side.log 2>&1 || fail "search aligned $side"
  $S/state49.sh "after inline search aligned $side $k" > /dev/null || fail state
done
{ echo "as built, medians in us: row s1-old s2-main s3-head s4-old s5-main s6-head"
  for f in $(find $CRITERION_HOME -name estimates.json -path '*/s1-old/*' | sort); do
    d=$(dirname $(dirname $f)); printf '%-44s' "${d#$CRITERION_HOME/}"
    for s in s1-old s2-main s3-head s4-old s5-main s6-head; do jq -r '.median.point_estimate' $d/$s/estimates.json | awk '{printf " %10.3f", $1/1e3}'; done; echo
  done
  echo "aligned, medians in us: row sa1-old sa2-head sa3-head sa4-old"
  for f in $(find $CRITERION_HOME -name estimates.json -path '*/sa1-old/*' | sort); do
    d=$(dirname $(dirname $f)); printf '%-44s' "${d#$CRITERION_HOME/}"
    for s in sa1-old sa2-head sa3-head sa4-old; do jq -r '.median.point_estimate' $d/$s/estimates.json | awk '{printf " %10.3f", $1/1e3}'; done; echo
  done; } | tee $O/search-table.txt
(cd $P && sha256sum results-15.2.56-inline-*/*.json) > $O/results.sha256
say "final58 done"
