#!/bin/sh
# 15.2.56: the tables of x58a.sh (variant B against old and the head, the head's second aligned driver set), added
# to collect58.sh's under <data dir>/phase2/final-<head sha7>/. Reads only. Usage: collect58x.sh <data dir>
set -u
T=/tmp/persia-wave8/t49; O=$T/final58; S=$T/scripts; H=$(cat $O/head.sha7); V=$T/inl/vB
D=${1:?data dir}/phase2/final-$H; R=$1/phase2/runs; X=$O/prof
cp $T/x58a.out $T/build-vB58.out $D/; cp $V/SHA256SUMS $D/SHA256SUMS-vB
cp $T/runs/t59w.tsv $T/runs/t59x.tsv $T/runs/t59y.tsv $T/runs/t59z.tsv $T/runs/t60a.tsv $R/
{ $S/sortedmed58.sh t59w base vb; $S/sortedmed58.sh t59x abase avb; $S/sortedmed58.sh t59y abase ahead5; $S/sortedmed58.sh t59z head vb; $S/sortedmed58.sh t60a ahead5 avb; } > $D/sorted-table-x58a.tsv
for f in $X/stat-y*.csv; do tag=$(basename $f .csv); tag=${tag#stat-}
  printf '%s\t%s\t%s\t%s\t%s\t%s\t%s\n' "${tag%-*}" "${tag##*-}" "$(grep ',instructions:u,' $f | cut -d, -f1)" "$(grep ',cycles:u,' $f | cut -d, -f1)" \
    "$(grep ',branch-misses:u,' $f | cut -d, -f1)" "$(jq -r '.rows.sorted.latency.p50_ms' $X/lat-stat-$tag.json)" "$(jq -r '.rows.sorted.latency.p50_ms' $X/lat-rec-$tag.json)"
done | sort -k1,1 -k2,2n > $D/prof/perfstat-x58a.tsv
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
symbols $D/prof/symbols-x58a.tsv yold yhead yvB
symbols $D/prof/symbols-x58a-aligned.tsv yaold yahead yavB
for tag in yold yhead yvB yaold yahead yavB; do for r in 1 2 3; do
  grep -E 'cache::BlockCache>::(get_item|get|miss)::|hashbrown::map::HashMap<persia_engine::segment::read::cache::Key, usize|RawTable<\(persia_engine::segment::read::cache::Key, usize\)>>::find|cache::State>::touch|stream::Stream>::block ' $X/$tag-$r.sym \
    | awk -F'\t' -v t=$tag -v r=$r '{ sym = $2; sub(/^ +/, "", sym); sub(/ +- -$/, "", sym); printf "%s\t%s\t%s\t%s\n", t, r, $1, sym }'
done; done > $D/prof/lookup-symbols-in-records-x58a.tsv
for b in adapter-persia adapter-persia-aligned first_pass first_pass-aligned; do
  nm -C --defined-only $V/$b | sed -E 's/^[0-9a-f]+ . //' | awk -v s=vB -v b=$b '
    /cache::BlockCache>::get_item::/ { n["BlockCache::get_item"]++ }
    /cache::BlockCache>::get::</ { n["BlockCache::get"]++ }
    /cache::BlockCache>::miss::/ { n["BlockCache::miss"]++ }
    /^<hashbrown::map::HashMap<persia_engine::segment::read::cache::Key, usize, [^ ]*>>::get::</ { n["HashMap<Key, usize>::get"]++ }
    /^<hashbrown::map::HashMap<persia_engine::segment::read::cache::Key, usize, [^ ]*>>::get_mut::</ { n["HashMap<Key, usize>::get_mut"]++ }
    /^<hashbrown::map::HashMap<persia_engine::segment::read::cache::Key, usize, [^ ]*>>::contains_key::</ { n["HashMap<Key, usize>::contains_key"]++ }
    /^<hashbrown::raw::RawTable<\(persia_engine::segment::read::cache::Key, usize\)>>::find::</ { n["RawTable<(Key, usize)>::find"]++ }
    /cache::State>::touch$/ { n["State::touch"]++ }
    /cache::State>::insert$/ { n["State::insert"]++ }
    /stream::Stream>::block$/ { n["Stream::block"]++ }
    END { for (k in n) printf "%s\t%s\t%s\t%d\n", s, b, k, n[k] }' | sort
done > $D/symbols-nm-vB.txt
echo "COLLECT-X OK $D"
