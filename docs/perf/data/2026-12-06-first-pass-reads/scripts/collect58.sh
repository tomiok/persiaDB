#!/bin/sh
# 15.2.56, the hit/miss split: the tables of the session of final58.sh and prof58.sh, written under
# <data dir>/phase2/final-<head sha7>/ and phase2/runs/. Reads only; run after the session.
# Usage: collect58.sh <data dir>
set -u
T=/tmp/persia-wave8/t49; O=$T/final58; B=$O/bin; S=$T/scripts; H=$(cat $O/head.sha7)
P=/home/tomasito/dev/persia-wt/perf-batch1/benches/compare
D=${1:?data dir}/phase2/final-$H; R=$1/phase2/runs; mkdir -p $D/prof $R
fail() { echo "STOP: $*"; exit 1; }
cp $O/SHA256SUMS $O/results.sha256 $O/reopen-table.txt $O/search-table.txt $D/
cp $T/build-final58.out $T/build-final58b.out $T/final58.out $D/
for side in old main head; do for n in 1 2; do
  j=$(ls $P/results-15.2.56-inline-$side-$n/*.json | head -1); [ -n "$j" ] || fail "no result $side $n"
  $B/$side/compare report $j > $D/report-$side-$n.md || fail "report $side $n"
done; done
$S/collect49.sh t59p | jq -s -f $S/first49.jq > $R/t59p-table.json || fail t59p
$S/passmed49.sh t59q > $R/t59q-pass.tsv || fail t59q
cp $T/runs/t59p.meta.jsonl $T/runs/t59q.meta.jsonl $T/runs/t59s.tsv $T/runs/t59t.tsv $T/runs/t59u.tsv $T/runs/t59v.tsv $R/
{ $S/sortedmed58.sh t59s base head; $S/sortedmed58.sh t59t abase ahead5; $S/sortedmed58.sh t59u main head; $S/sortedmed58.sh t59v amain ahead5; } > $D/sorted-table.tsv
# The profile: one line per run, then cycles by symbol.
X=$O/prof; cp $T/prof58.out $D/prof/
for f in $X/stat-*.csv; do tag=$(basename $f .csv); tag=${tag#stat-}
  printf '%s\t%s\t%s\t%s\t%s\t%s\t%s\n' "${tag%-*}" "${tag##*-}" "$(grep ',instructions:u,' $f | cut -d, -f1)" "$(grep ',cycles:u,' $f | cut -d, -f1)" \
    "$(grep ',branch-misses:u,' $f | cut -d, -f1)" "$(jq -r '.rows.sorted.latency.p50_ms' $X/lat-stat-$tag.json)" "$(jq -r '.rows.sorted.latency.p50_ms' $X/lat-rec-$tag.json)"
done | sort -k1,1 -k2,2n > $D/prof/perfstat.tsv
# Cycles by symbol: per side the mean over its three records of (percent of the record's samples x its event count),
# in 10^6 cycles; the symbols whole (demangled), sorted by the head's difference from old. One file per group.
symbols() { # out, then the sides (the first is the reference)
  out=$1; shift
  for side in "$@"; do for r in 1 2 3; do
    c=$(cat $X/$side-$r.count); awk -F'\t' -v s=$side -v c=$c '{ sym = $2; sub(/^ +/, "", sym); sub(/ +- -$/, "", sym); printf "%s\t%.4f\t%s\n", s, $1 / 100 * c / 1e6 / 3, sym }' $X/$side-$r.sym
  done; done | awk -F'\t' -v sides="$*" 'BEGIN { n = split(sides, S, " ") }
    { v[$1 SUBSEP $3] += $2; seen[$3] = 1; tot[$1] += $2 }
    END { printf "%.2f", tot[S[n]] - tot[S[1]]; for (i = 1; i <= n; i++) printf "\t%.2f", tot[S[i]]; printf "\tTOTAL\n"
      for (k in seen) { printf "%.2f", v[S[n] SUBSEP k] - v[S[1] SUBSEP k]; for (i = 1; i <= n; i++) printf "\t%.2f", v[S[i] SUBSEP k]; printf "\t%s\n", k } }' \
    | sort -t "$(printf '\t')" -k1,1gr | awk -F'\t' '{ m = 0; for (i = 2; i < NF; i++) if ($i > m) m = $i; if (m >= 1 || $NF == "TOTAL") print }' > $out
}
symbols $D/prof/symbols.tsv old main head
symbols $D/prof/symbols-aligned.tsv aold amain ahead
symbols $D/prof/symbols-variants.tsv xold xhead xvB xvC
$S/symbols58.sh > $D/symbols-nm.txt
# Which lookup functions are symbols with samples in the records (the dynamic check of symbols-nm.txt).
for tag in old main head aold amain ahead xvB xvC; do for r in 1 2 3; do
  grep -E 'cache::BlockCache>::(get_item|get|miss)::|hashbrown::map::HashMap<persia_engine::segment::read::cache::Key, usize|RawTable<\(persia_engine::segment::read::cache::Key, usize\)>>::find|cache::State>::touch|stream::Stream>::block ' $X/$tag-$r.sym \
    | awk -F'\t' -v t=$tag -v r=$r '{ sym = $2; sub(/^ +/, "", sym); sub(/ +- -$/, "", sym); printf "%s\t%s\t%s\t%s\n", t, r, $1, sym }'
done; done > $D/prof/lookup-symbols-in-records.tsv
echo "COLLECT OK $D"
