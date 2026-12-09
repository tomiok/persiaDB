#!/bin/sh
# 15.2.53 step 1: every table of the finding's §9.12 from the runs (t53a, t53b, t53c) into $T/tables/. A side's
# figure is the median over its iterations (the method of §9.1's tables); each script names its own columns.
set -eu
T=/tmp/persia-wave8/t53; S=$T/scripts; R=$T/runs; O=$T/tables; mkdir -p $O
# The cold pass by row (t53a, no instrumentation): p50 / p99 / sum and the disk counters (passmed49.sh's columns).
$S/passmed53.sh t53a > $O/t53a-pass.tsv
# Each query's requests and sectors (the four rows this section reads), then requests per query and their sizes.
for f in $R/t53a/*.jsonl; do $S/query53.sh $f; done | awk -F'\t' '$4 ~ /^(term|and|phrase|overconstrained)\/exact$/' > $O/t53a-queries.tsv
$S/req53.sh < $O/t53a-queries.tsv > $O/t53a-requests.tsv
# The queries paired base / main by whether they made a disk request.
for row in term/exact and/exact phrase/exact overconstrained/exact; do
  awk -v R=$row -v B=base-rw-pass -v M=main-rw-pass -f $S/pair53.awk $O/t53a-queries.tsv | sort | sed "s|^|$row\t|"
done > $O/t53a-pairs.tsv
# The read logs, flattened and sorted (not committed: 48 230 and 42 902 lines).
for L in t53b t53c; do for f in $R/$L/*.jsonl; do $S/flat53.sh $f; done | $S/sort53.sh > $R/$L-flat.tsv; done
# Block reads, fast reads and hints by row and section (t53b).
awk -f $S/blocks53.awk $R/t53b-flat.tsv > $O/t53b-blocks-runs.tsv
(printf 'side\trow\tsection\titers\tblocks\tfast\thinted\thinted_fast\thint_calls\thinted_blocks\thinted_read\n'
 awk -v N=5 -v K=1,3,4 -v F=5 -v L=11 -f $S/med53.awk $O/t53b-blocks-runs.tsv) > $O/t53b-blocks.tsv
# Main's hints against the base's reads, query by query.
awk -v B=base-i-rw-pass -v M=main-i-rw-pass -f $S/join53.awk $R/t53b-flat.tsv | LC_ALL=C sort -t "$(printf '\t')" -k2,2 -k3,3 -k4,4 -k1,1n > $O/t53b-join-runs.tsv
(printf 'row\tsection\tclass\titers\tblocks\n'
 awk -F'\t' -v OFS='\t' '{print $2,$3,$4,$1,$5}' $O/t53b-join-runs.tsv | awk -v N=5 -v K=1,2,3 -v F=5 -v L=5 -f $S/med53.awk) > $O/t53b-join.tsv
# Candidate (a) simulated over main's log, both conditions, W = 8 blocks; and the flipped queries it covers.
for P in R A; do
  awk -v S=main-i-rw-pass -v W=8 -v P=$P -f $S/sim53.awk $R/t53b-flat.tsv > $O/t53b-sim-$P-runs.tsv
  (printf 'row\titers\treads\tslow\tslow_in_window\twindows\twindow_blocks_new\tnew_never_read\twindow_blocks_again\twindow_blocks_asked\n'
   awk -F'\t' -v OFS='\t' '{print $2,$1,$3,$4,$5,$6,$7,$8,$9,$10}' $O/t53b-sim-$P-runs.tsv | awk -v N=5 -v K=1 -v F=3 -v L=10 -f $S/med53.awk) > $O/t53b-sim-$P.tsv
  for row in and/exact overconstrained/exact term/exact; do $S/flipped53.sh $row 8 $P | sed "s|^|$row\t|"; done > $O/t53b-flipped-$P.tsv
done
cp $R/flipped-and_exact.txt $R/flipped-overconstrained_exact.txt $R/flipped-term_exact.txt $O/
# The page-cache probes (t53c), the engine's proxies for the kernel's condition, and the readahead's origins.
awk -f $S/probe53.awk $R/t53c-flat.tsv > $O/t53c-probe-runs.tsv
(printf 'side\trow\ttag\titers\trecords\tmiss\tctx\tfired\twin_pages\tfull_before\tbeyond_pages\n'
 awk -v N=3 -v K=1,3,4 -v F=5 -v L=11 -f $S/med53.awk $O/t53c-probe-runs.tsv) > $O/t53c-probe.tsv
awk -v S=main-i+probe-rw-pass -f $S/proxy53.awk $R/t53c-flat.tsv | LC_ALL=C sort -t "$(printf '\t')" -k2,2 -k3,8 -k1,1n > $O/t53c-proxy-runs.tsv
(printf 'row\tctx\tR\tA\tR2\tA2\tAW\titers\thints\n'
 awk -F'\t' -v OFS='\t' '{print $2,$3,$4,$5,$6,$7,$8,$1,$9}' $O/t53c-proxy-runs.tsv | awk -v N=3 -v K=1,2,3,4,5,6,7 -v F=9 -v L=9 -f $S/med53.awk) > $O/t53c-proxy.tsv
for row in and_exact overconstrained_exact; do
  awk -v S=base-i+probe-rw-pass -v FL=$R/flipped-$row.txt -f $S/origin53.awk $R/t53c-flat.tsv | LC_ALL=C sort -k1,1n -k2,2 -k3,3 | sed "s|^|$row\t|"
done > $O/t53c-origin.tsv
# The open and the first query (t53a): median of 7 per side.
for s in base-rw main-rw base-ro main-ro; do
  jq -s -r --arg s $s '[.[] | select(.first_query_ms != null)] | [$s, length, (map(.open_ms) | sort | .[length/2|floor]), (map(.first_query_ms) | sort | .[length/2|floor])] | @tsv' $R/t53a/*-$s-pass-cold.jsonl
done > $O/t53a-first.tsv
echo POST OK
# Row totals of the read log (each run's sum over sections, then the median over iterations), and of the join's
# classes (a class absent from a run counts 0 there).
(printf 'side\trow\titers\tblocks\tfast\thinted\thinted_fast\thint_calls\thinted_blocks\thinted_read\n'
 awk -F'\t' -v OFS='\t' '{k = $1 OFS $3 OFS $2; for (c = 5; c <= 11; c++) t[k, c] += $c; if (!(k in s)) { s[k] = 1; o[++n] = k } }
   END { for (i = 1; i <= n; i++) { k = o[i]; printf "%s", k; for (c = 5; c <= 11; c++) printf "\t%d", t[k, c]; printf "\n" } }' $O/t53b-blocks-runs.tsv |
 awk -v K=1,2 -v F=4 -v L=10 -f $S/med53.awk) > $O/t53b-rows.tsv
(printf 'row\tclass\titers\tblocks\n'
 awk -F'\t' -v OFS='\t' '{ split($4, c, ":"); g = $2 OFS c[1] ":" c[2]; t[$1, g] += $5; it[$1] = 1; gs[g] = 1 }
   END { for (g in gs) for (i in it) print g, i, t[i, g] + 0 }' $O/t53b-join-runs.tsv | LC_ALL=C sort -t "$(printf '\t')" -k1,2 -k3,3n |
 awk -v K=1,2 -v F=4 -v L=4 -f $S/med53.awk) > $O/t53b-join-rows.tsv
echo ROWS OK
# Candidate (a) over the whole pass (each run's sum over rows, then the median), and the bytes main's pass reads.
for P in R A; do
  (printf 'iters\tslow\tslow_in_window\twindows\twindow_blocks_new\tnew_never_read\twindow_blocks_again\twindow_blocks_asked\n'
   awk -F'\t' -v OFS='\t' '{ s[$1] += $4; c[$1] += $5; w[$1] += $6; e[$1] += $7; v[$1] += $8; a[$1] += $9; h[$1] += $10 } END { for (i in s) print "pass", i, s[i], c[i], w[i], e[i], v[i], a[i], h[i] }' $O/t53b-sim-$P-runs.tsv |
   LC_ALL=C sort -k2,2n | awk -v K=1 -v F=3 -v L=9 -f $S/med53.awk | cut -f2-) > $O/t53b-sim-$P-pass.tsv
done
(printf 'side\titers\tblock_reads\tKiB\n'
 awk -F'\t' -v OFS='\t' '$5 == "block" { n[$2 OFS $1]++; b[$2 OFS $1] += $12 } END { for (k in n) print k, n[k], b[k] / 1024 }' $R/t53b-flat.tsv |
 LC_ALL=C sort -k1,1 -k2,2n | awk -v K=1 -v F=3 -v L=4 -f $S/med53.awk) > $O/t53b-pass-bytes.tsv
echo PASS OK
# The estimate of §9.12 item 6 (est53.sh): a row's quantile at main with every query candidate (a) covers given the
# lower of its old and its main latency.
(printf 'row\tcovered_queries\tcovered_flipped\tmain\testimate\told\tcondition\tquantile\n'
 for P in A R; do for q in 0.5 0.99; do for row in and/exact overconstrained/exact; do
   $S/est53.sh $row 8 $P $q | sed "s|\$|\t$P\t$q|"; done; done; done) > $O/t53b-est.tsv
# The same for each iteration of t53b (the coverage above is iteration 1's): whether another iteration changes it.
(printf 'row\tcovered_queries\tcovered_flipped\tmain\testimate\told\tcondition\tquantile\titeration\n'
 for P in A R; do for q in 0.5 0.99; do for row in and/exact overconstrained/exact; do for i in 1 2 3 4 5; do
   $S/est53.sh $row 8 $P $q $i | sed "s|\$|\t$P\t$q\t$i|"; done; done; done; done) > $O/t53b-est-iters.tsv
echo EST OK
# The proxies against the kernel's condition, per run then the median (proxy53.awk's classes summed per run): the
# hints in the context case, and for each proxy (AW: candidate (a)'s whole condition) the hints it marks in that case and
# outside it.
(printf 'row\titers\tctx\tR_ctx\tR_not\tR2_ctx\tR2_not\tA2_ctx\tA2_not\tAW_ctx\tAW_not\n'
 awk -F'\t' -v OFS='\t' '{ k = $2 OFS $1; if (!(k in s)) { s[k] = 1; o[++n] = k }
     if ($3) c[k] += $9; if ($4) { if ($3) rc[k] += $9; else rn[k] += $9 } if ($6) { if ($3) r2c[k] += $9; else r2n[k] += $9 } if ($7) { if ($3) a2c[k] += $9; else a2n[k] += $9 } if ($8) { if ($3) awc[k] += $9; else awn[k] += $9 } }
   END { for (i = 1; i <= n; i++) { k = o[i]; print k, c[k] + 0, rc[k] + 0, rn[k] + 0, r2c[k] + 0, r2n[k] + 0, a2c[k] + 0, a2n[k] + 0, awc[k] + 0, awn[k] + 0 } }' $O/t53c-proxy-runs.tsv |
 awk -v N=3 -v K=1 -v F=3 -v L=11 -f $S/med53.awk) > $O/t53c-proxy-rows.tsv
echo PROXY OK
