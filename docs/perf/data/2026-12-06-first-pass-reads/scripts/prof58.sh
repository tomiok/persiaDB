#!/bin/sh
# 15.2.56, the hit/miss split: cycles by symbol of the comparison harness's adapter (benches/compare,
# adapter-persia) on the warm `sorted` row, at the code before #169 (old, 196c6b1), at main (7c24d48) and at the
# head, on one index (the finding's 200k copy, 6 segments, checked by size and SHA-256 before and after), as
# prof57.sh took it. Per side and round: one `adapter-persia profile --kinds sorted --passes 20` under `perf stat`
# (instructions, cycles, branch misses, user space) and one under `perf record -e cycles:u -F 20000`; three rounds,
# the sides alternating; then the same for the three adapters built with every function aligned (a<side>). The
# latencies the command prints are context (BENCHMARKS: never a measured row).
# Usage: systemd-inhibit --what=idle:sleep prof58.sh
set -u
T=/tmp/persia-wave8/t49; B=$T/final58/bin; O=$T/final58/prof; S=$T/scripts
Q=/home/tomasito/dev/persia-wt/perf-batch1/benches/compare/data/msmarco/200k/queries-1.jsonl
F=$T/idx/bench.persia; SHA=b7f398a2d90e3c00b704f99a4850eeed51023d373aab2242718e54d7b6696f51
fail() { echo "STOP: $*"; exit 1; }
mkdir -p $O
[ "$(sha256sum < $F | cut -d' ' -f1)" = $SHA ] || fail "index sha before"
(cd $B && sha256sum -c --quiet $T/final58/SHA256SUMS) || fail "binaries changed"
i=0; while :; do l=$(cut -d' ' -f1 /proc/loadavg); busy=$(pgrep -x 'cargo|rustc|rust-analyzer|clippy-driver' | wc -l); [ "$busy" = 0 ] && awk "BEGIN{exit !($l < 1.0)}" && break; i=$((i+1)); [ $i -gt 360 ] && fail "not quiet"; sleep 5; done
$S/state49.sh "before prof58 (adapter, sorted, old main head)" > /dev/null || fail state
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
for r in 1 2 3; do for side in old main head; do one $side-$r $B/$side/adapter-persia; done; done
for r in 1 2 3; do for side in old main head; do one a$side-$r $B/$side/adapter-persia-aligned; done; done
# Context, after the three sides: two variants of the split that were tried and not kept, built from the head
# with scripts/exp58-B-touch-inlined.diff (vB: `State::touch` inlined always too) and
# scripts/exp58-C-get-inlined-into-touch.diff (vC: `touch` never inlined and the map's only `get`, which the
# compiler then inlines into it), alternating with old and head (x<side>).
V=$T/inl
echo "93f658330b2a64dda90357d3ed35b60cf424c788d9f4632e8a5a22a3e6e957a0  $V/vB/adapter-persia
cf46424496ba1bb4be512b3da924a2a6e88c0916b9118bd5be76873330e5107d  $V/vC/adapter-persia" | sha256sum -c --quiet || fail "variants changed"
for r in 1 2 3; do one xold-$r $B/old/adapter-persia; one xhead-$r $B/head/adapter-persia; one xvB-$r $V/vB/adapter-persia; one xvC-$r $V/vC/adapter-persia; done
$S/state49.sh "after prof58" > /dev/null || fail state
[ "$(sha256sum < $F | cut -d' ' -f1)" = $SHA ] || fail "index sha after"
echo "PROF OK"
