#!/bin/sh
# 15.2.56, after final58.sh and prof58.sh: variant B of the split (scripts/exp58-B-touch-inlined.diff, built by
# build-vB58.sh as the head's four binaries are) against the code before #169 (old) and against the head, and a
# second set of the head's aligned driver rounds. One session under one sleep inhibitor:
#   1. the driver's warm `sorted` rounds (sorted49.sh, 20 rounds, base, head, head, base): old against vB as built
#      (t59w) and aligned (t59x); old against the head aligned, a second set (t59y); the head against vB as built
#      (t59z) and aligned (t60a);
#   2. the adapter's profile as prof58.sh takes it, three rounds alternating: old, head, vB with every function
#      aligned (tags yaold, yahead, yavB); old, head, vB as built (tags yold, yhead, yvB).
# Usage: systemd-inhibit --what=idle:sleep x58a.sh
set -u
T=/tmp/persia-wave8/t49; B=$T/final58/bin; O=$T/final58/prof; S=$T/scripts; V=$T/inl/vB
Q=/home/tomasito/dev/persia-wt/perf-batch1/benches/compare/data/msmarco/200k/queries-1.jsonl
F=$T/idx/bench.persia; SHA=b7f398a2d90e3c00b704f99a4850eeed51023d373aab2242718e54d7b6696f51
fail() { echo "STOP: $*"; exit 1; }
(cd $B && sha256sum -c --quiet $T/final58/SHA256SUMS) || fail "binaries changed"
(cd $V && sha256sum -c --quiet SHA256SUMS) || fail "vB changed"
cmp -s $V/first_pass $T/bin/first_pass-vb || fail "first_pass-vb"; cmp -s $V/first_pass-aligned $T/bin/first_pass-avb || fail "first_pass-avb"
cmp -s $B/head/first_pass $T/bin/first_pass-head || fail "first_pass-head"; cmp -s $B/head/first_pass-aligned $T/bin/first_pass-ahead5 || fail "first_pass-ahead5"
cmp -s $B/old/first_pass $T/bin/first_pass-base || fail "first_pass-base"; cmp -s $B/old/first_pass-aligned $T/bin/first_pass-abase || fail "first_pass-abase"
[ "$(sha256sum < $F | cut -d' ' -f1)" = $SHA ] || fail "index sha before"
echo "$(date -Is) x58a start"
$S/sorted49.sh t59w 20 base vb || fail t59w
$S/sorted49.sh t59x 20 abase avb || fail t59x
$S/sorted49.sh t59y 20 abase ahead5 || fail t59y
$S/sorted49.sh t59z 20 head vb || fail t59z
$S/sorted49.sh t60a 20 ahead5 avb || fail t60a
$S/state49.sh "before x58a profile (adapter, sorted, old head vB)" > /dev/null || fail state
cat $F > /dev/null
one() { # tag binary
  run="$2 profile --dir $T/idx --queries $Q --kinds sorted --passes 20 --warmup-passes 1"
  perf stat -x, -e instructions:u,cycles:u,branch-misses:u -o $O/stat-$1.csv $run > $O/lat-stat-$1.json 2> $O/err-stat-$1.txt || fail "stat $1"
  perf record -q -e cycles:u -F 20000 -o $O/$1.data $run > $O/lat-rec-$1.json 2> $O/err-rec-$1.txt || fail "record $1"
  perf report -i $O/$1.data --no-children --sort symbol --stdio 2>/dev/null | grep -v '^#' | grep -v '^$' \
    | awk '{pct=$1; sub(/%/,"",pct); $1=""; $2=""; print pct "\t" $0}' > $O/$1.sym
  perf report -i $O/$1.data --stdio 2>/dev/null | grep -m1 'Event count' | awk '{print $NF}' > $O/$1.count
  echo "$(date -Is) $1 done"
}
for r in 1 2 3; do one yaold-$r $B/old/adapter-persia-aligned; one yahead-$r $B/head/adapter-persia-aligned; one yavB-$r $V/adapter-persia-aligned; done
for r in 1 2 3; do one yold-$r $B/old/adapter-persia; one yhead-$r $B/head/adapter-persia; one yvB-$r $V/adapter-persia; done
$S/state49.sh "after x58a" > /dev/null || fail state
[ "$(sha256sum < $F | cut -d' ' -f1)" = $SHA ] || fail "index sha after"
echo "$(date -Is) X58A OK"
