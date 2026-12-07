#!/bin/sh
# 15.2.49 phase 1: alternating cold runs on the 200k index (#165's base-shape copy, size and SHA-256 checked before
# and after), one process per run, each after an eviction (fdatasync + posix_fadvise DONTNEED, no sudo, #165's pcache)
# that mincore verifies (0 resident pages, else stop); then <warm> warm runs of each side (the file read first).
# Derived from 15.2.43's run-cold43.sh. A side is <binary>-<mode>[-pass]:
#   <binary>  a first_pass build in $T/bin (base, instr, or a prototype: p-<name>)
#   <mode>    rw (Db::open read-write) or ro (read-only)
#   -pass     after the open and the first query, the harness's cold pass (every query of its plan, in its order);
#             -pass<N> runs the pass N times in the process (the later ones are the harness's warm rows)
# A prototype side is p-<variant>-<mode>[-pass]: the prototype binary named in $T/scripts/proto-binary, run with the
# environment variable P49 set to the one line of $T/scripts/env-<variant> (the switches of scripts/proto49-*.diff).
# Each run's output (one JSON line for the open and first query, one per query of the pass) goes to
# $T/runs/<label>/<iter>-<side>-<temp>.jsonl; $T/runs/<label>.meta.jsonl has one line per run (residency before and
# after). The order rotates by one each iteration. The profiling state is read back before and after, never changed.
# Usage: run49.sh <label> <iterations> <warm> <side>...
set -u
T=/tmp/persia-wave8/t49; P=$T/bin/pcache; F=$T/idx/bench.persia; LABEL=$1; N=$2; WARM=$3; shift 3; SIDES="$*"
CSV=/tmp/persia-wave8/t49/state-phase2.csv  # phase 2: copied to the data directory as profiling-state-phase2.csv (phase 1 wrote profiling-state.csv)
fail() { echo "STOP: $*"; exit 1; }
SIZE=84250720; SHA=b7f398a2d90e3c00b704f99a4850eeed51023d373aab2242718e54d7b6696f51
OUT=$T/runs/$LABEL; META=$T/runs/$LABEL.meta.jsonl; [ -e $OUT ] && fail "$OUT exists"; mkdir -p $OUT
[ "$(stat -c %s $F)" = $SIZE ] || fail "size"
[ "$(sha256sum < $F | cut -d' ' -f1)" = $SHA ] || fail "sha before"
state() {
  s=$(/tmp/persia-wave8/state $CSV "$1 load1=$(cut -d' ' -f1 /proc/loadavg)")
  case $s in *,performance,1,1,*) ;; *) fail "profiling state: $s";; esac
}
# Quiet: load1 < 1.0 and no cargo/rustc for up to 30 min.
i=0; while :; do
  l=$(cut -d' ' -f1 /proc/loadavg); busy=$(pgrep -x 'cargo|rustc|rust-analyzer|clippy-driver' | wc -l)
  [ "$busy" = 0 ] && awk "BEGIN{exit !($l < 1.0)}" && break
  i=$((i+1)); [ $i -gt 360 ] && fail "not quiet"; sleep 5
done
state "before $LABEL"
date -Is > $T/runs/$LABEL.start
cmd() {
  side=$1; pass=""; case $side in *-pass) pass="--pass"; side=${side%-pass};; *-pass[0-9]*) pass="--passes ${side##*-pass}"; side=${side%-pass*};; esac
  mode=${side##*-}; bin=${side%-*}; ro=""
  case $mode in rw) ;; ro) ro="--read-only";; *) fail "side $1";; esac
  pre=""
  case $bin in p-*) v=${bin#p-}; [ -f $T/scripts/env-$v ] || fail "no scripts/env-$v"; pre="env P49=$(cat $T/scripts/env-$v)"; bin=p-$(cat $T/scripts/proto-binary);; esac
  [ -x $T/bin/first_pass-$bin ] || fail "no binary for $1"
  echo "$pre $T/bin/first_pass-$bin $F $ro $pass"
}
res() { $P resident $F | sed 's/.*resident_pages=\([0-9]*\)\/.*/\1/'; }
one() { # side temp
  side=$1; temp=$2; c=$(cmd $side) || fail "$c"
  if [ $temp = cold ]; then
    $P evict $F > /dev/null || fail evict
    rb=$(res); [ "$rb" = 0 ] || fail "not evicted: $rb pages resident"
  else
    cat $F > /dev/null; rb=$(res)
  fi
  $c > $OUT/$k-$side-$temp.jsonl || fail "run $side"
  ra=$(res)
  echo "{\"label\":\"$LABEL\",\"iter\":$k,\"side\":\"$side\",\"temp\":\"$temp\",\"resident_before\":$rb,\"resident_after\":$ra,\"pages\":20570,\"at\":\"$(date -Is)\"}" >> $META
}
for s in $SIDES; do cmd $s > /dev/null || fail "side $s"; done
k=1; while [ $k -le $N ]; do
  set -- $SIDES; r=$(( (k - 1) % $# )); while [ $r -gt 0 ]; do x=$1; shift; set -- "$@" $x; r=$((r - 1)); done
  for side in "$@"; do one $side cold; done
  k=$((k+1))
done
k=1; while [ $k -le $WARM ]; do for side in $SIDES; do one $side warm; done; k=$((k+1)); done
[ "$(sha256sum < $F | cut -d' ' -f1)" = $SHA ] || fail "sha after"
date -Is > $T/runs/$LABEL.end
state "after $LABEL"
echo "RUN OK $OUT"
