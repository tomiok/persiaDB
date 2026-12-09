#!/bin/sh
# 15.2.53 step 1: the queries of a row that made no disk request at the base and one or more at main (pair53.awk's
# none/io, by the median over t53a's iterations), and, in main's read log (t53b), how many of their waiting block
# reads (30 µs or more) an earlier window of candidate (a) would have covered (sim53.awk's rule, W blocks).
# Usage: flipped53.sh <row> [W] [P]   (P: R or A, as sim53.awk)
# Output, one line per iteration: iter flipped_queries flipped_queries_that_wait (make a block read of 30 µs or more)
#   waiting_reads covered queries_all_covered (flipped queries that wait whose every waiting read is covered)
T=/tmp/persia-wave8/t53; R=$1; W=${2:-8}; P=${3:-R}
awk -F'\t' -v R=$R '
function med(s,   n, a, i, j, t) { n = split(s, a, " "); for (i = 2; i <= n; i++) { t = a[i] + 0; for (j = i - 1; j >= 1 && a[j] + 0 > t; j--) a[j+1] = a[j]; a[j+1] = t } return (n % 2) ? a[(n+1)/2] : (a[n/2] + a[n/2+1]) / 2 }
$4 == R { rq[$2, $3] = rq[$2, $3] " " $6; q[$3] = 1 }
END { for (s in q) if (med(rq["base-rw-pass", s]) == 0 && med(rq["main-rw-pass", s]) > 0) print s }' $T/tables/t53a-queries.tsv > /tmp/persia-wave8/t53/runs/flipped-$(echo $R | tr / _).txt
awk -F'\t' -v W=$W -v P=$P -v S=main-i-rw-pass -v FL=$T/runs/flipped-$(echo $R | tr / _).txt '
BEGIN { while ((getline l < FL) > 0) fl[l] = 1 }
$2 != S { next }
{ sec = $10 "|" $6 "|" $7; it = $1 }
function known(k) { return (k in rd) || (P == "A" && ((k in hd) || (k in cov))) }
$5 == "hint" { for (i = $8; i <= $9; i++) { if (known(it SUBSEP sec "|" (i - 1)) && known(it SUBSEP sec "|" (i - 2))) for (j = i + 1; j < i + W; j++) cov[it, sec "|" j] = 1; hd[it, sec "|" i] = 1 } }
$5 == "block" { k = it SUBSEP sec "|" $8; rd[k] = 1
  if (($3 in fl) && $13 >= 30000) { w[it]++; qw[it, $3]++; if (k in cov) { c[it]++; qc[it, $3]++ } } }
END { for (g in qw) { split(g, p, SUBSEP); wq[p[1]]++; if (qc[g] == qw[g]) all[p[1]]++ }
  nf = 0; for (q in fl) nf++
  for (it in w) print it, nf, wq[it] + 0, w[it], c[it] + 0, all[it] + 0 }' $T/runs/t53b-flat.tsv | sort -n
