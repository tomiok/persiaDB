#!/bin/sh
# 15.2.56, cycles by line (measurement only): stat61.sh's counters on a list of adapter binaries, a pair (old,
# head) per tag: the relinks of shuf61.sh (the same object code at other addresses: s1 to s12 in the first
# session, s13 to s48 in the second), the unshuffled aligned adapters (s0) and the adapters built alone as built
# (alone). With a fifth argument the second side of a pair has that name in the list and in the output: the third
# session's `main` (shuf61m.sh's relinks of 7c24d48 against old's; the argument was added for it). Each binary
# runs `profile --kinds sorted --passes 20 --warmup-passes 1` once per group of events and round; within a round
# the tags run in the list's order, old then the second side in odd rounds, the second side then old in even
# ones. Groups as in stat61.sh (m, s, f, b). Every binary is checked against every SHA256SUMS* file of final61
# and must be in one (since the fifth session; before, the checks were of SHA256SUMS, SHA256SUMS-shuf and, for a
# second side other than head, SHA256SUMS-shuf-<side>, which every binary of the first four sessions is in but
# the fourth session's ws pair, in SHA256SUMS-ws only and checked by sess61d.sh).
# The list: one line per binary, "tag side path-under-final61/bin".
# Output, one line per count: <out>.tsv = round, place (1 or 2), tag, side, group, event, count; <out>-p50.tsv =
# round, place, tag, side, group, the `sorted` p50 the adapter printed (ms; context, never a measured row).
# Usage: systemd-inhibit --what=idle:sleep statx61.sh <label> <rounds> "<groups>" <list> [second side, default head]
#        [first side, default old]   (the sixth argument names the first side in the list and in the output)
# Corrected after its runs, from the review of #173 (2026-12-08): a p50 that jq reads as null or missing stops it
# (jq -e; it wrote "null"); the sixth argument is new. The runs/*-p50.tsv committed before step E hold no null (1696
# numbers, stat61.sh's s61a among them); step E's four, made with jq -e, add 1288.
set -u
T=/tmp/persia-wave8/t49; O=$T/final61; B=$O/bin; S=$T/scripts
Q=/home/tomasito/dev/persia-wt/perf-batch1/benches/compare/data/msmarco/200k/queries-1.jsonl
F=$T/idx/bench.persia; SHA=b7f398a2d90e3c00b704f99a4850eeed51023d373aab2242718e54d7b6696f51
L=${1:?label}; N=${2:?rounds}; G=${3:?groups}; LIST=${4:?list}; H2=${5:-head}; H1=${6:-old}
fail() { echo "STOP: $*"; exit 1; }
case $N in [1-9]|[1-9][0-9]) ;; *) fail "rounds: a number from 1 to 99, not '$N'";; esac
for g in $G; do case $g in m|s|f|b) ;; *) fail "group $g";; esac; done
for s in "$H1" "$H2"; do case $s in ""|*[!A-Za-z0-9_.-]*) fail "side name '$s'";; esac; done; [ "$H1" != "$H2" ] || fail "both sides $H1"
[ -s "$LIST" ] || fail "no list $LIST"
mkdir -p $O/runs $O/stat; OUT=$O/runs/$L.tsv; [ -e $OUT ] && fail "$OUT exists"
for f in $O/SHA256SUMS*; do (cd $B && sha256sum -c --quiet $f) || fail "binaries changed ($f)"; done
for t in $(awk '{ print $3 }' $LIST | sort -u); do grep -q " $t\$" $O/SHA256SUMS* || fail "no checksum for $t"; done
TAGS=$(awk '!seen[$1]++ { print $1 }' $LIST)
for t in $TAGS; do for side in $H1 $H2; do
  [ "$(awk -v t=$t -v s=$side '$1 == t && $2 == s' $LIST | wc -l)" = 1 ] || fail "list: $t needs one $side binary"
  [ -x "$B/$(awk -v t=$t -v s=$side '$1 == t && $2 == s { print $3 }' $LIST)" ] || fail "list: no binary for $t $side"
done; done
[ "$(sha256sum < $F | cut -d' ' -f1)" = $SHA ] || fail "index sha before"
i=0; while :; do l=$(cut -d' ' -f1 /proc/loadavg); busy=$(pgrep -x 'cargo|rustc|rust-analyzer|clippy-driver' | wc -l); [ "$busy" = 0 ] && awk "BEGIN{exit !($l < 1.0)}" && break; i=$((i+1)); [ $i -gt 360 ] && fail "not quiet"; sleep 5; done
echo "$(date -Is) statx61 $L start"
cat $F > /dev/null
events() { case $1 in
  m) echo instructions:u,cycles:u,branch-misses:u;;
  s) echo cycles:u,ls_stlf:u,ls_bad_status2.stli_other:u,ex_ret_brn_resync:u,ls_misal_accesses:u;;
  f) echo cycles:u,de_dis_uops_from_decoder.decoder_dispatched:u,de_dis_uops_from_decoder.opcache_dispatched:u,ic_fetch_stall.ic_stall_any:u,L1-dcache-load-misses:u;;
  b) echo cycles:u,bp_l1_btb_correct:u,bp_l2_btb_correct:u,bp_de_redirect:u,ex_ret_brn_ind_misp:u;;
esac; }
one() { # round, place, tag, side
  bin=$B/$(awk -v t=$3 -v s=$4 '$1 == t && $2 == s { print $3 }' $LIST)
  run="$bin profile --dir $T/idx --queries $Q --kinds sorted --passes 20 --warmup-passes 1"
  for g in $G; do
    c=$O/stat/$L-$3-$4-$1-$g.csv; ev=$(events $g)
    rm -f $c; perf stat -x, -e $ev -o $c $run > $O/stat/$L-out.json 2> $O/stat/$L-err.txt || fail "stat $3 $4 round $1 group $g"
    for e in $(echo $ev | tr ',' ' '); do
      awk -F, -v e=$e '$3 == e && $1 ~ /^[0-9]+$/ && $1 + 0 > 0 && $5 == "100.00" { ok = 1 } END { exit !ok }' $c || fail "stat $3 $4 round $1: no full count of $e"
      printf '%s\t%s\t%s\t%s\t%s\t%s\t%s\n' $1 $2 $3 $4 $g ${e%:u} "$(awk -F, -v e=$e '$3 == e { print $1 }' $c)" >> $OUT
    done
    p=$(jq -er '.rows.sorted.latency.p50_ms' $O/stat/$L-out.json) || fail "p50 $3 $4"; printf '%s\t%s\t%s\t%s\t%s\t%s\n' $1 $2 $3 $4 $g "$p" >> $O/runs/$L-p50.tsv
  done
}
r=1; while [ $r -le $N ]; do
  $S/state49.sh "before statx61 $L round $r" > /dev/null || fail state
  for t in $TAGS; do if [ $((r % 2)) = 1 ]; then one $r 1 $t $H1; one $r 2 $t $H2; else one $r 1 $t $H2; one $r 2 $t $H1; fi; done
  $S/state49.sh "after statx61 $L round $r" > /dev/null || fail state
  echo "$(date -Is) round $r done"
  r=$((r+1))
done
[ "$(sha256sum < $F | cut -d' ' -f1)" = $SHA ] || fail "index sha after"
echo "$(date -Is) STATX61 OK $OUT"
