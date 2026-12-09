#!/bin/sh
# 15.2.56, cycles by line (measurement only): perf records of the warm `sorted` row on stat61.sh's four kinds of
# binary (aa, af: the adapter aligned, and aligned with frame pointers; da, df: the driver likewise), old (196c6b1)
# and head (4f00e71), the commands stat61.sh runs. Per round, kind and side: one `perf record -e cycles:u -F 20000`
# (<kind>-<side>-<round>.data, for the cycles by symbol, by instruction and by line); for the two frame-pointer
# kinds one more with `--call-graph fp` (<kind>-<side>-<round>-cg.data, for the callers). The sides alternate old,
# head. Nothing is read from the records here (post61.sh does, afterwards, from the same binaries).
# With an event, a period and a name after the kinds (as run: `3 "aa af da df"
# de_dis_uops_from_decoder.decoder_dispatched:u 200003 dec`), the records are of that event, one sample every
# <period> events (<kind>-<side>-<round>-<name>.data), with no call-graph record.
# Limitations, as run: old's record is always taken before head's in a round: the records are not counterbalanced,
# the counters of stat61.sh are. The profiling state is read before and after each rec61.sh run (about 30 s for the
# cycles, 20 s for the decoder's µops), not around each record.
# Usage: systemd-inhibit --what=idle:sleep rec61.sh <rounds> [kinds [event period name]]
# Corrected after its runs, from the review of #173 (2026-12-08): every kind is checked (aa af da df) before
# anything is recorded, and the limitations above are stated. The committed records and outputs are unchanged.
set -u
T=/tmp/persia-wave8/t49; O=$T/final61; B=$O/bin; S=$T/scripts; P=$O/prof
Q=/home/tomasito/dev/persia-wt/perf-batch1/benches/compare/data/msmarco/200k/queries-1.jsonl
F=$T/idx/bench.persia; SHA=b7f398a2d90e3c00b704f99a4850eeed51023d373aab2242718e54d7b6696f51
N=${1:?rounds}; K=${2:-aa af da df}; EV=${3:-}; PER=${4:-}; NAME=${5:-}
fail() { echo "STOP: $*"; exit 1; }
case $N in [1-9]) ;; *) fail "rounds: 1 to 9, not '$N'";; esac
[ -z "$EV" ] || { [ -n "$PER" ] && [ -n "$NAME" ]; } || fail "an event needs a period and a name"
nk=0; for k in $K; do case $k in aa|af|da|df) ;; *) fail "kind: aa, af, da or df, not '$k'";; esac; nk=$((nk+1)); done
[ $nk -gt 0 ] || fail "no kind"
mkdir -p $P
(cd $B && sha256sum -c --quiet $O/SHA256SUMS) || fail "binaries changed"
[ "$(sha256sum < $F | cut -d' ' -f1)" = $SHA ] || fail "index sha before"
i=0; while :; do l=$(cut -d' ' -f1 /proc/loadavg); busy=$(pgrep -x 'cargo|rustc|rust-analyzer|clippy-driver' | wc -l); [ "$busy" = 0 ] && awk "BEGIN{exit !($l < 1.0)}" && break; i=$((i+1)); [ $i -gt 360 ] && fail "not quiet"; sleep 5; done
echo "$(date -Is) rec61 start ($N rounds; $K; ${EV:-cycles:u at 20 kHz})"
$S/state49.sh "before rec61 ${NAME:-cycles} ($K)" > /dev/null || fail state
cat $F > /dev/null
one() { # round, kind, side
  case $2 in
    aa) bin=$B/$3/adapter-persia-aligned;; af) bin=$B/$3/adapter-persia-afp;;
    da) bin=$B/$3/first_pass-aligned;; df) bin=$B/$3/first_pass-afp;; *) fail "kind $2";;
  esac
  case $2 in a*) run="$bin profile --dir $T/idx --queries $Q --kinds sorted --passes 20 --warmup-passes 1";; *) run="$bin $F --passes 9 --kinds sorted";; esac
  if [ -n "$EV" ]; then
    d=$P/$2-$3-$1-$NAME.data; [ -e $d ] && fail "$d exists"
    perf record -q -e $EV -c $PER -o $d $run > /dev/null 2> $P/err-$2-$3-$1-$NAME.txt || fail "record $EV $2 $3 $1"
    [ -s $d ] || fail "record $EV $2 $3 $1 (empty)"
    return 0
  fi
  d=$P/$2-$3-$1.data; [ -e $d ] && fail "$d exists"
  perf record -q -e cycles:u -F 20000 -o $d $run > /dev/null 2> $P/err-$2-$3-$1.txt || fail "record $2 $3 $1"
  [ -s $d ] || fail "record $2 $3 $1 (empty)"
  case $2 in *f)
    perf record -q -e cycles:u -F 20000 --call-graph fp -o $P/$2-$3-$1-cg.data $run > /dev/null 2> $P/err-$2-$3-$1-cg.txt || fail "record cg $2 $3 $1"
    [ -s $P/$2-$3-$1-cg.data ] || fail "record cg $2 $3 $1 (empty)";;
  esac
}
r=1; while [ $r -le $N ]; do for k in $K; do for side in old head; do one $r $k $side; done; done; echo "$(date -Is) round $r done"; r=$((r+1)); done
$S/state49.sh "after rec61 ${NAME:-cycles} ($K)" > /dev/null || fail state
[ "$(sha256sum < $F | cut -d' ' -f1)" = $SHA ] || fail "index sha after"
echo "$(date -Is) REC61 OK"
