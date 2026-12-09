# 15.2.53 step 1: the queries of one row at two sides, paired by their place in the plan (seq): each query's median
# over the iterations of its latency and of its disk requests, then the queries by whether they made a request at each
# side, with the median latency of each group at each side. Input: query53.sh's TSV; -v R=<row> -v B=<side> -v M=<side>.
# Output TSV: group queries base_ms main_ms (groups: none/none, none/io, io/none, io/io: base / main)
BEGIN { FS = OFS = "\t" }
function med(s,   n, a, i, j, t) { n = split(s, a, " "); for (i = 2; i <= n; i++) { t = a[i] + 0; for (j = i - 1; j >= 1 && a[j] + 0 > t; j--) a[j+1] = a[j]; a[j+1] = t } return (n % 2) ? a[(n+1)/2] : (a[n/2] + a[n/2+1]) / 2 }
$4 == R && ($2 == B || $2 == M) { ms[$2, $3] = ms[$2, $3] " " $5; rq[$2, $3] = rq[$2, $3] " " $6; q[$3] = 1 }
END { for (s in q) { gb = (med(rq[B, s]) > 0) ? "io" : "none"; gm = (med(rq[M, s]) > 0) ? "io" : "none"; g = gb "/" gm
    n[g]++; mb[g] = mb[g] " " med(ms[B, s]); mm[g] = mm[g] " " med(ms[M, s]) }
  for (g in n) print g, n[g], med(mb[g]), med(mm[g]) }
