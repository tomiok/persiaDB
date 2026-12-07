#!/bin/sh
# 15.2.56: cycles by symbol of the comparison harness's adapter (benches/compare, adapter-persia) on the warm
# `sorted` row, at the code before #169 (old, 196c6b1), at main (19ed142) and at the head, on one index (the
# finding's 200k copy, 6 segments, checked by size and SHA-256 before and after). Per side and round: one
# `adapter-persia profile --kinds sorted --passes 20` under `perf stat` (instructions, cycles, branch misses, user
# space) and one under `perf record -e cycles:u -F 20000`; three rounds, the sides alternating. The latencies the
# command prints are context (BENCHMARKS: never a measured row). Usage: systemd-inhibit --what=idle:sleep prof57.sh
set -u
T=/tmp/persia-wave8/t49; B=$T/final57/bin; O=$T/final57/prof; S=$T/scripts
Q=/home/tomasito/dev/persia-wt/perf-batch1/benches/compare/data/msmarco/200k/queries-1.jsonl
F=$T/idx/bench.persia; SHA=b7f398a2d90e3c00b704f99a4850eeed51023d373aab2242718e54d7b6696f51
fail() { echo "STOP: $*"; exit 1; }
mkdir -p $O
[ "$(sha256sum < $F | cut -d' ' -f1)" = $SHA ] || fail "index sha before"
(cd $B && sha256sum -c --quiet $T/final57/SHA256SUMS) || fail "binaries changed"
$S/state49.sh "before prof57 (adapter, sorted, old main head)" > /dev/null || fail state
cat $F > /dev/null
for r in 1 2 3; do for side in old main head; do
  run="$B/$side/adapter-persia profile --dir $T/idx --queries $Q --kinds sorted --passes 20 --warmup-passes 1"
  perf stat -x, -e instructions:u,cycles:u,branch-misses:u -o $O/stat-$side-$r.csv $run > $O/lat-stat-$side-$r.json 2> $O/err-stat-$side-$r.txt || fail "stat $side $r"
  perf record -q -e cycles:u -F 20000 -o $O/$side-$r.data $run > $O/lat-rec-$side-$r.json 2> $O/err-rec-$side-$r.txt || fail "record $side $r"
  perf report -i $O/$side-$r.data --no-children --sort symbol --stdio 2>/dev/null | grep -v '^#' | grep -v '^$' \
    | awk '{pct=$1; sub(/%/,"",pct); $1=""; $2=""; print pct "\t" $0}' > $O/$side-$r.sym
  perf report -i $O/$side-$r.data --stdio 2>/dev/null | grep -m1 'Event count' | awk '{print $NF}' > $O/$side-$r.count
  echo "$(date -Is) $side $r done"
done; done
$S/state49.sh "after prof57" > /dev/null || fail state
[ "$(sha256sum < $F | cut -d' ' -f1)" = $SHA ] || fail "index sha after"
echo "PROF OK"
