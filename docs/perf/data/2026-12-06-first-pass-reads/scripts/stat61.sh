#!/bin/sh
# 15.2.56, cycles by line (measurement only): counters of the warm `sorted` row on the aligned builds of old
# (196c6b1) and head (4f00e71), many rounds alternating. Four kinds of binary, each built with every function the
# build compiles aligned (build61.sh; final61/bin/{old,head}):
#   aa  the adapter (benches/compare, adapter-persia), aligned as §9.10's          adapter-persia-aligned
#   af  the same with frame pointers                                               adapter-persia-afp
#   da  the finding's driver (first_pass), aligned as §9.10's                      first_pass-aligned
#   df  the same with frame pointers and line tables                               first_pass-afp
# The adapter runs `profile --kinds sorted --passes 20 --warmup-passes 1` (4 000 warm queries, as prof58.sh); the
# driver runs `<index> --passes 9 --kinds sorted` read-write (pass 0 fills the block cache, 1 600 warm queries, as
# sorted49.sh). Per round and kind the sides run old, head, head, old; each of those four places runs the binary
# once per group of events under `perf stat` (user space only; a group is at most five events, so that none is
# multiplexed: a count that did not run 100 % of the time stops the script):
#   m  instructions, cycles, branch-misses                         (the method of §9.9 and §9.10)
#   s  cycles, ls_stlf, ls_bad_status2.stli_other, ex_ret_brn_resync, ls_misal_accesses      (store to load)
#   f  cycles, uops from the decoder, uops from the op cache, ic_fetch_stall.ic_stall_any, L1-dcache-load-misses
#   b  cycles, bp_l1_btb_correct, bp_l2_btb_correct, bp_de_redirect, ex_ret_brn_ind_misp     (branch targets)
# Output, one line per count: <out>.tsv = round, place in the round (1 to 4), kind, side, group, event, count;
# <out>-p50.tsv = round, place, kind, side, group, the `sorted` p50 the adapter printed (ms; context, never a
# measured row). The index is checked by SHA-256 before and after, the binaries by SHA-256 before, the
# profiling state before and after every round.
# Usage: systemd-inhibit --what=idle:sleep stat61.sh <label> <rounds> [kinds, default "aa af da df"]
set -u
T=/tmp/persia-wave8/t49; O=$T/final61; B=$O/bin; S=$T/scripts
Q=/home/tomasito/dev/persia-wt/perf-batch1/benches/compare/data/msmarco/200k/queries-1.jsonl
F=$T/idx/bench.persia; SHA=b7f398a2d90e3c00b704f99a4850eeed51023d373aab2242718e54d7b6696f51
L=${1:?label}; N=${2:?rounds}; K=${3:-aa af da df}
fail() { echo "STOP: $*"; exit 1; }
case $N in [1-9]|[1-9][0-9]) ;; *) fail "rounds: a number from 1 to 99, not '$N'";; esac
mkdir -p $O/runs $O/stat; OUT=$O/runs/$L.tsv; [ -e $OUT ] && fail "$OUT exists"
(cd $B && sha256sum -c --quiet $O/SHA256SUMS) || fail "binaries changed"
[ "$(sha256sum < $F | cut -d' ' -f1)" = $SHA ] || fail "index sha before"
i=0; while :; do l=$(cut -d' ' -f1 /proc/loadavg); busy=$(pgrep -x 'cargo|rustc|rust-analyzer|clippy-driver' | wc -l); [ "$busy" = 0 ] && awk "BEGIN{exit !($l < 1.0)}" && break; i=$((i+1)); [ $i -gt 360 ] && fail "not quiet"; sleep 5; done
echo "$(date -Is) stat61 $L start"
cat $F > /dev/null
events() { case $1 in
  m) echo instructions:u,cycles:u,branch-misses:u;;
  s) echo cycles:u,ls_stlf:u,ls_bad_status2.stli_other:u,ex_ret_brn_resync:u,ls_misal_accesses:u;;
  f) echo cycles:u,de_dis_uops_from_decoder.decoder_dispatched:u,de_dis_uops_from_decoder.opcache_dispatched:u,ic_fetch_stall.ic_stall_any:u,L1-dcache-load-misses:u;;
  b) echo cycles:u,bp_l1_btb_correct:u,bp_l2_btb_correct:u,bp_de_redirect:u,ex_ret_brn_ind_misp:u;;
esac; }
one() { # round, place, kind, side
  case $3 in
    aa) bin=$B/$4/adapter-persia-aligned;; af) bin=$B/$4/adapter-persia-afp;;
    da) bin=$B/$4/first_pass-aligned;; df) bin=$B/$4/first_pass-afp;; *) fail "kind $3";;
  esac
  case $3 in a*) run="$bin profile --dir $T/idx --queries $Q --kinds sorted --passes 20 --warmup-passes 1";; *) run="$bin $F --passes 9 --kinds sorted";; esac
  for g in m s f b; do
    c=$O/stat/$L-$3-$4-$1-$2-$g.csv; ev=$(events $g)
    rm -f $c; perf stat -x, -e $ev -o $c $run > $O/stat/$L-out.json 2> $O/stat/$L-err.txt || fail "stat $3 $4 round $1 place $2 group $g"
    for e in $(echo $ev | tr ',' ' '); do
      awk -F, -v e=$e '$3 == e && $1 ~ /^[0-9]+$/ && $1 + 0 > 0 && $5 == "100.00" { ok = 1 } END { exit !ok }' $c || fail "stat $3 $4 round $1 place $2: no full count of $e"
      printf '%s\t%s\t%s\t%s\t%s\t%s\t%s\n' $1 $2 $3 $4 $g ${e%:u} "$(awk -F, -v e=$e '$3 == e { print $1 }' $c)" >> $OUT
    done
    case $3 in a*) p=$(jq -r '.rows.sorted.latency.p50_ms' $O/stat/$L-out.json) || fail "p50 $3 $4"; printf '%s\t%s\t%s\t%s\t%s\t%s\n' $1 $2 $3 $4 $g "$p" >> $O/runs/$L-p50.tsv;; esac
  done
}
r=1; while [ $r -le $N ]; do
  $S/state49.sh "before stat61 $L round $r" > /dev/null || fail state
  for k in $K; do j=0; for side in old head head old; do j=$((j+1)); one $r $j $k $side; done; done
  $S/state49.sh "after stat61 $L round $r" > /dev/null || fail state
  echo "$(date -Is) round $r done"
  r=$((r+1))
done
[ "$(sha256sum < $F | cut -d' ' -f1)" = $SHA ] || fail "index sha after"
[ "$(wc -l < $OUT)" = $((N * $(echo $K | wc -w) * 4 * 18)) ] || fail "$OUT: $(wc -l < $OUT) lines"
echo "$(date -Is) STAT61 OK $OUT"
