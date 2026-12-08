#!/bin/sh
# 15.2.56, a check of §9.10's builds: the as-built adapters of the harness (final58/bin/{old,main,head}) are built
# with `cargo build --workspace` in the compare workspace; the aligned adapters and the variants (vB, vC) with
# `-p adapter-persia`, which gives another binary of the same code (53.5 MB against 57.3 MB: the workspace build
# unifies the dependencies' features with the harness's and the other adapter's). So vB as built was profiled
# against old and head binaries of the other kind. Here: the adapter's profile as prof58.sh takes it, three rounds
# alternating, on old, head and vB all built `-p adapter-persia` as built (tags pold, phead, pvB; final58/bin/p,
# SHA256SUMS-p; the head's at a3f5319e, whose code is afd3eba's but for a comment), with the harness's old and head
# (`--workspace`; tags wold, whead) in the same rounds.
# Usage: systemd-inhibit --what=idle:sleep x58d.sh [first round] [last round]   (run as: rounds 1 to 3, then 4 to 9)
set -u
T=/tmp/persia-wave8/t49; B=$T/final58/bin; O=$T/final58/prof; S=$T/scripts
Q=/home/tomasito/dev/persia-wt/perf-batch1/benches/compare/data/msmarco/200k/queries-1.jsonl
F=$T/idx/bench.persia; SHA=b7f398a2d90e3c00b704f99a4850eeed51023d373aab2242718e54d7b6696f51
fail() { echo "STOP: $*"; exit 1; }
(cd $B && sha256sum -c --quiet $T/final58/SHA256SUMS && sha256sum -c --quiet $T/final58/SHA256SUMS-p) || fail "binaries changed"
[ "$(sha256sum < $F | cut -d' ' -f1)" = $SHA ] || fail "index sha before"
i=0; while :; do l=$(cut -d' ' -f1 /proc/loadavg); busy=$(pgrep -x 'cargo|rustc|rust-analyzer|clippy-driver' | wc -l); [ "$busy" = 0 ] && awk "BEGIN{exit !($l < 1.0)}" && break; i=$((i+1)); [ $i -gt 360 ] && fail "not quiet"; sleep 5; done
echo "$(date -Is) x58d start"
$S/state49.sh "before x58d profile (adapter, sorted, single-package builds)" > /dev/null || fail state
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
for r in $(seq ${1:-1} ${2:-3}); do one wold-$r $B/old/adapter-persia; one whead-$r $B/head/adapter-persia; one pold-$r $B/p/adapter-persia-old; one phead-$r $B/p/adapter-persia-head; one pvB-$r $B/p/adapter-persia-vB; done
$S/state49.sh "after x58d" > /dev/null || fail state
[ "$(sha256sum < $F | cut -d' ' -f1)" = $SHA ] || fail "index sha after"
echo "$(date -Is) X58D OK"
