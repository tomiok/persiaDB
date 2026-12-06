#!/bin/sh
# 15.2.43 phase 1: alternating cold opens of the 200k index (#165's copy, SHA-256 checked before and after), each
# after an eviction (fdatasync + posix_fadvise DONTNEED, no sudo, #165's pcache) that mincore verifies (0 resident
# pages, else stop); then 5 warm opens of each. Derived from 15.2.45's run-cold45.sh.
# Sides (one process per open):
#   base-rw / base-ro    phase 2: the driver at the base 9c0dfa1; impl-rw / impl-ro: at the 15.2.43 head (build-ab.sh)
#   head-rw / head-ro    the driver at 9c0dfa1 (Db::open read-write / read-only, then the first query)
#   instr-rw / instr-ro  the same with step spans (#165's instrumentation, resolved for 15.2.45)
#   lazy-rw              the prototype: real container recovery, then footers, tables, FSTs by pread (no frame CRC)
#   lazy-rwt             the same, each frame's 8-byte trailer read with its footer
#   lazy-ro              the prototype read-only, by pread
#   lazy-rom             the prototype read-only, as slices of one mapping of 12288..log_end
#   lazy2-rw             the prototype with --willneed support (lazy_open2), without it: the same reads as lazy-rw
#   lazy2-rww / lazy2-row  lazy_open2 --willneed, read-write / read-only (pread)
# The order rotates by one each iteration. Usage: run-cold43.sh <label> <iterations> <side>...
set -u
T=/tmp/persia-wave8/t43; P=$T/bin/pcache; F=$T/idx/bench.persia; LABEL=$1; N=$2; shift 2; SIDES="$*"
fail() { echo "STOP: $*"; exit 1; }
SIZE=84250720; SHA=b7f398a2d90e3c00b704f99a4850eeed51023d373aab2242718e54d7b6696f51
OUT=$T/runs/$LABEL.jsonl; mkdir -p $T/runs; [ -e $OUT ] && fail "$OUT exists"
[ "$(stat -c %s $F)" = $SIZE ] || fail "size"
[ "$(sha256sum < $F | cut -d' ' -f1)" = $SHA ] || fail "sha before"
# Quiet: load1 < 1.0 and no cargo/rustc for up to 30 min.
i=0; while :; do
  l=$(cut -d' ' -f1 /proc/loadavg); busy=$(pgrep -x 'cargo|rustc|rust-analyzer|clippy-driver' | wc -l)
  [ "$busy" = 0 ] && awk "BEGIN{exit !($l < 1.0)}" && break
  i=$((i+1)); [ $i -gt 360 ] && fail "not quiet"; sleep 5
done
$T/scripts/state.sh "before $LABEL"
cmd() {
  case $1 in
    base-rw) echo "$T/bin/cold_open-base $F --query dimensions";;
    base-ro) echo "$T/bin/cold_open-base $F --read-only --query dimensions";;
    impl-rw) echo "$T/bin/cold_open-impl $F --query dimensions";;
    impl-ro) echo "$T/bin/cold_open-impl $F --read-only --query dimensions";;
    head-rw) echo "$T/bin/cold_open-head $F --query dimensions";;
    head-ro) echo "$T/bin/cold_open-head $F --read-only --query dimensions";;
    instr-rw) echo "$T/bin/cold_open-instr $F --query dimensions";;
    instr-ro) echo "$T/bin/cold_open-instr $F --read-only --query dimensions";;
    lazy-rw) echo "$T/bin/lazy_open $F";;
    lazy-rwt) echo "$T/bin/lazy_open $F --trailer";;
    lazy-ro) echo "$T/bin/lazy_open $F --read-only";;
    lazy-rom) echo "$T/bin/lazy_open $F --read-only --mmap";;
    lazy2-rw) echo "$T/bin/lazy_open2 $F";;
    lazy2-rww) echo "$T/bin/lazy_open2 $F --willneed";;
    lazy2-row) echo "$T/bin/lazy_open2 $F --read-only --willneed";;
    *) fail "side $1";;
  esac
}
res() { $P resident $F | sed 's/.*resident_pages=\([0-9]*\)\/.*/\1/'; }
one() { # side temp
  side=$1; temp=$2; c=$(cmd $side)
  if [ $temp = cold ]; then
    $P evict $F > /dev/null || fail evict
    rb=$(res); [ "$rb" = 0 ] || fail "not evicted: $rb pages resident"
  else
    cat $F > /dev/null; rb=$(res)
  fi
  j=$($c) || fail "run $side"
  ra=$(res)
  echo "{\"label\":\"$LABEL\",\"iter\":$k,\"side\":\"$side\",\"temp\":\"$temp\",\"resident_before\":$rb,\"resident_after\":$ra,\"pages\":20570,\"r\":$j}" >> $OUT
}
k=1; while [ $k -le $N ]; do
  set -- $SIDES; r=$(( (k - 1) % $# )); while [ $r -gt 0 ]; do x=$1; shift; set -- "$@" $x; r=$((r - 1)); done
  for side in "$@"; do one $side cold; done
  k=$((k+1))
done
k=1; while [ $k -le 5 ]; do for side in $SIDES; do one $side warm; done; k=$((k+1)); done
[ "$(sha256sum < $F | cut -d' ' -f1)" = $SHA ] || fail "sha after"
$T/scripts/state.sh "after $LABEL"
echo "RUN OK $OUT"
