#!/bin/sh
# 15.2.53 step 1, an estimate (not a measurement): a row's cold quantile Q at main if every query of the row whose
# waiting block reads (30 µs or more) candidate (a)'s simulated windows all cover (sim53.awk's rule, W blocks,
# condition P, iteration I of t53b, 1 by default) took the lower of its old and its main latency, and every other query
# its main latency (each query's median over t53a's 7 iterations). Queries that wait for no block read of their own keep
# their main latency. Usage: est53.sh <row> [W] [P] [Q] [I]
# Output: row covered_queries covered_flipped main estimate old (the quantile of each)
T=/tmp/persia-wave8/t53; R=$1; W=${2:-8}; P=${3:-A}; Q=${4:-0.5}; I=${5:-1}; FL=$T/runs/flipped-$(echo $R | tr / _).txt
C=$T/runs/est-covered-$(echo $R | tr / _)-$P$([ $I = 1 ] || echo -i$I).txt
awk -F'\t' -v W=$W -v P=$P -v I=$I -v S=main-i-rw-pass -v R=$R '
$2 != S || $1 != I { next }
{ sec = $10 "|" $6 "|" $7; it = $1 }
function known(k) { return (k in rd) || (P == "A" && ((k in hd) || (k in cov))) }
$5 == "hint" { for (i = $8; i <= $9; i++) { if (known(it SUBSEP sec "|" (i - 1)) && known(it SUBSEP sec "|" (i - 2))) for (j = i + 1; j < i + W; j++) cov[it, sec "|" j] = 1; hd[it, sec "|" i] = 1 } }
$5 == "block" { k = it SUBSEP sec "|" $8; rd[k] = 1; if ($4 == R && $13 >= 30000) { qw[$3]++; if (k in cov) qc[$3]++ } }
END { for (q in qw) if (qc[q] == qw[q]) print q }' $T/runs/t53b-flat.tsv > $C
awk -F'\t' -v Q=$Q -v R=$R -v C=$C -v FL=$FL '
function med(s,   n, a, i, j, t) { n = split(s, a, " "); for (i = 2; i <= n; i++) { t = a[i] + 0; for (j = i - 1; j >= 1 && a[j] + 0 > t; j--) a[j+1] = a[j]; a[j+1] = t } return (n % 2) ? a[(n+1)/2] : (a[n/2] + a[n/2+1]) / 2 }
function pq(s,   n, a, i, j, t, k) { n = split(s, a, " "); for (i = 2; i <= n; i++) { t = a[i] + 0; for (j = i - 1; j >= 1 && a[j] + 0 > t; j--) a[j+1] = a[j]; a[j+1] = t } k = int(n * Q); if (k < n * Q) k++; return a[k] }
BEGIN { while ((getline l < C) > 0) { cv[l] = 1; nc++ } while ((getline l < FL) > 0) if (l in cv) nf++ }
$4 == R && ($2 == "base-rw-pass" || $2 == "main-rw-pass") { ms[$2, $3] = ms[$2, $3] " " $5; q[$3] = 1 }
END { for (s in q) { b = med(ms["base-rw-pass", s]); m = med(ms["main-rw-pass", s]); lb = lb " " b; lm = lm " " m; le = le " " (((s in cv) && b < m) ? b : m) }
  printf "%s\t%d\t%d\t%.4f\t%.4f\t%.4f\n", R, nc, nf, pq(lm), pq(le), pq(lb) }' $T/tables/t53a-queries.tsv
