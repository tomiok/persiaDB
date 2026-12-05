#!/bin/sh
# t12/t13: alternating cold opens of the 200k index (profile-persia-t33-after copy) by the given binaries (bin/cold_open-<side>),
# read-write and read-only, each after an eviction that mincore verifies; then warm opens; then cold dd of the file.
# Usage: run-cold2.sh <label> <iterations> <side>... (the order rotates by one each iteration)
set -u
T=/tmp/persia-wave8/t12; O=$T/out; S=$T/scripts; P=$T/pcache/pcache; F=$T/idx/bench.persia; LABEL=$1; N=$2; shift 2; SIDES="$*"
fail() { echo "STOP: $*"; exit 1; }
SIZE=84250720; SHA=b7f398a2d90e3c00b704f99a4850eeed51023d373aab2242718e54d7b6696f51
OUT=$O/runs/$LABEL.jsonl; mkdir -p $O/runs; [ -e $OUT ] && fail "$OUT exists"
[ "$(stat -c %s $F)" = $SIZE ] || fail "size"
[ "$(sha256sum < $F | cut -d' ' -f1)" = $SHA ] || fail "sha before"
# Quiet: load1 < 1.0 and no cargo/rustc for up to 30 min.
i=0; while :; do
  l=$(cut -d' ' -f1 /proc/loadavg); busy=$(pgrep -x 'cargo|rustc|rust-analyzer|clippy-driver' | wc -l)
  [ "$busy" = 0 ] && awk "BEGIN{exit !($l < 1.0)}" && break
  i=$((i+1)); [ $i -gt 360 ] && fail "not quiet"; sleep 5
done
$S/machine-state.sh "before $LABEL"
one() { # side mode cold|warm
  side=$1; mode=$2; temp=$3; flag=""; [ $mode = ro ] && flag=--read-only
  if [ $temp = cold ]; then
    $P evict $F > /dev/null || fail evict
    rb=$($P resident $F | sed 's/.*resident_pages=\([0-9]*\)\/.*/\1/')
  else
    cat $F > /dev/null; rb=$($P resident $F | sed 's/.*resident_pages=\([0-9]*\)\/.*/\1/')
  fi
  j=$($T/bin/cold_open-$side $F $flag --query dimensions) || fail "run $side $mode"
  ra=$($P resident $F | sed 's/.*resident_pages=\([0-9]*\)\/.*/\1/')
  echo "{\"label\":\"$LABEL\",\"iter\":$k,\"side\":\"$side\",\"mode\":\"$mode\",\"temp\":\"$temp\",\"resident_before\":$rb,\"resident_after\":$ra,\"pages\":20570,\"r\":$j}" >> $OUT
}
k=1; while [ $k -le $N ]; do
  set -- $SIDES; r=$(( (k - 1) % $# )); while [ $r -gt 0 ]; do x=$1; shift; set -- "$@" $x; r=$((r - 1)); done
  for side in "$@"; do one $side rw cold; one $side ro cold; done
  k=$((k+1))
done
k=1; while [ $k -le 5 ]; do for side in $SIDES; do one $side rw warm; one $side ro warm; done; k=$((k+1)); done
# The disk floor: the whole file read cold with dd (bs 32 MiB), 5 times.
k=1; while [ $k -le 5 ]; do
  $P evict $F > /dev/null; rb=$($P resident $F | sed 's/.*resident_pages=\([0-9]*\)\/.*/\1/')
  s=$(date +%s%N); dd if=$F of=/dev/null bs=32M status=none; e=$(date +%s%N)
  echo "{\"label\":\"$LABEL\",\"iter\":$k,\"side\":\"dd\",\"mode\":\"read\",\"temp\":\"cold\",\"resident_before\":$rb,\"ms\":$(( (e-s)/1000 ))e-3}" >> $OUT
  k=$((k+1))
done
[ "$(sha256sum < $F | cut -d' ' -f1)" = $SHA ] || fail "sha after"
$S/machine-state.sh "after $LABEL"
echo "RUN OK $OUT"
