#!/bin/sh
# 15.2.45: alternating cold opens of the 200k index (a copy of #165's, SHA-256 checked before and after) by the given
# binaries (bin/cold_open-<side>), read-write then read-only, each after an eviction (posix_fadvise DONTNEED, no sudo)
# that mincore verifies (0 resident pages, else stop); then warm opens. Derived from #165's run-cold2.sh with this
# session's paths. Usage: run-cold45.sh <label> <iterations> <side>... (the order rotates by one each iteration)
set -u
W=/tmp/persia-wave8/w10; C=$W/cold; P=$C/pcache; F=$W/idx/bench.persia; LABEL=$1; N=$2; shift 2; SIDES="$*"
fail() { echo "STOP: $*"; exit 1; }
SIZE=84250720; SHA=b7f398a2d90e3c00b704f99a4850eeed51023d373aab2242718e54d7b6696f51
OUT=$C/runs/$LABEL.jsonl; mkdir -p $C/runs; [ -e $OUT ] && fail "$OUT exists"
[ "$(stat -c %s $F)" = $SIZE ] || fail "size"
[ "$(sha256sum < $F | cut -d' ' -f1)" = $SHA ] || fail "sha before"
# Quiet: load1 < 1.0 and no cargo/rustc for up to 30 min.
i=0; while :; do
  l=$(cut -d' ' -f1 /proc/loadavg); busy=$(pgrep -x 'cargo|rustc|rust-analyzer|clippy-driver' | wc -l)
  [ "$busy" = 0 ] && awk "BEGIN{exit !($l < 1.0)}" && break
  i=$((i+1)); [ $i -gt 360 ] && fail "not quiet"; sleep 5
done
$W/state.sh "before cold $LABEL"
one() { # side mode temp
  side=$1; mode=$2; temp=$3; flag=""; [ $mode = ro ] && flag=--read-only
  if [ $temp = cold ]; then
    $P evict $F > /dev/null || fail evict
    rb=$($P resident $F | sed 's/.*resident_pages=\([0-9]*\)\/.*/\1/')
    [ "$rb" = 0 ] || fail "not evicted: $rb pages resident"
  else
    cat $F > /dev/null; rb=$($P resident $F | sed 's/.*resident_pages=\([0-9]*\)\/.*/\1/')
  fi
  j=$($C/bin/cold_open-$side $F $flag --query dimensions) || fail "run $side $mode"
  ra=$($P resident $F | sed 's/.*resident_pages=\([0-9]*\)\/.*/\1/')
  echo "{\"label\":\"$LABEL\",\"iter\":$k,\"side\":\"$side\",\"mode\":\"$mode\",\"temp\":\"$temp\",\"resident_before\":$rb,\"resident_after\":$ra,\"pages\":20570,\"r\":$j}" >> $OUT
}
k=1; while [ $k -le $N ]; do
  set -- $SIDES; r=$(( (k - 1) % $# )); while [ $r -gt 0 ]; do x=$1; shift; set -- "$@" $x; r=$((r - 1)); done
  for side in "$@"; do one $side rw cold; one $side ro cold; done
  k=$((k+1))
done
k=1; while [ $k -le 5 ]; do for side in $SIDES; do one $side rw warm; one $side ro warm; done; k=$((k+1)); done
[ "$(sha256sum < $F | cut -d' ' -f1)" = $SHA ] || fail "sha after"
$W/state.sh "after cold $LABEL"
echo "RUN OK $OUT"
