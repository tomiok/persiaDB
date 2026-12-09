#!/bin/sh
# 15.2.53 step 1: the disk requests of each query of the cold pass, by row: per run (side, iteration), then the median
# over a side's iterations. Input: query53.sh's TSV on stdin (iter side seq row ms requests sectors misses).
# Output TSV: side row iters n q_io req req_per_q req_per_qio med_qio p90_qio max_qio kib_per_req
#             req_le20 req_20_40 req_gt40 (requests in queries whose KiB per request is <= 20, 20 to 40, > 40)
awk -F'\t' '
function sortn(a, n,   i, j, t) { for (i = 2; i <= n; i++) { t = a[i]; for (j = i - 1; j >= 1 && a[j] > t; j--) a[j+1] = a[j]; a[j+1] = t } }
function pct(a, n, p,   k) { if (n == 0) return 0; k = int(n * p); if (k < n * p) k++; if (k < 1) k = 1; return a[k] }
{ k = $2 SUBSEP $1 SUBSEP $4; n[k]++; if (!(k in seen)) { seen[k] = 1; keys[++nk] = k }
  if ($6 > 0) { qi[k]++; r[k, qi[k]] = $6; req[k] += $6; sec[k] += $7; kpr = $7 / 2 / $6
    if (kpr <= 20) le20[k] += $6; else if (kpr <= 40) m2040[k] += $6; else gt40[k] += $6 } }
END { for (i = 1; i <= nk; i++) { k = keys[i]; split(k, p, SUBSEP); m = qi[k] + 0; delete a; for (j = 1; j <= m; j++) a[j] = r[k, j]; sortn(a, m)
  printf "%s\t%s\t%s\t%d\t%d\t%d\t%.3f\t%.3f\t%s\t%s\t%s\t%.2f\t%d\t%d\t%d\n", p[1], p[2], p[3], n[k], m, req[k], req[k] / n[k], (m ? req[k] / m : 0),
    pct(a, m, 0.5), pct(a, m, 0.9), (m ? a[m] : 0), (req[k] ? sec[k] / 2 / req[k] : 0), le20[k], m2040[k], gt40[k] } }' |
awk -F'\t' '
function med(s,   n, a, i, j, t) { n = split(s, a, " "); for (i = 2; i <= n; i++) { t = a[i] + 0; for (j = i - 1; j >= 1 && a[j] + 0 > t; j--) a[j+1] = a[j]; a[j+1] = t } return (n % 2) ? a[(n+1)/2] : (a[n/2] + a[n/2+1]) / 2 }
{ k = $1 SUBSEP $3; if (!(k in it)) keys[++nk] = k; it[k]++; for (c = 4; c <= 15; c++) v[k, c] = v[k, c] " " $c }
END { print "side\trow\titers\tn\tq_io\treq\treq_per_q\treq_per_qio\tmed_qio\tp90_qio\tmax_qio\tkib_per_req\treq_le20\treq_20_40\treq_gt40"
  for (i = 1; i <= nk; i++) { k = keys[i]; split(k, p, SUBSEP); printf "%s\t%s\t%d", p[1], p[2], it[k]; for (c = 4; c <= 15; c++) printf "\t%g", med(v[k, c]); printf "\n" } }'
