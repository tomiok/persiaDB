# 15.2.53 step 1: the median over a side's iterations of per-run TSV columns. -v K=<key columns, e.g. "1,3,4">
# -v F=<first value column> -v L=<last value column> [-v N=<iterations>]: with N, a key absent from some runs counts 0
# in each of them (the scripts that make the per-run tables print a key only where its count is 1 or more), and the
# iteration column prints N. Prints the keys, the iteration count, then the medians, in first-seen order.
BEGIN { FS = OFS = "\t"; nk = split(K, kc, ",") }
function med(s,   n, a, i, j, t) { n = split(s, a, " "); for (i = 2; i <= n; i++) { t = a[i] + 0; for (j = i - 1; j >= 1 && a[j] + 0 > t; j--) a[j+1] = a[j]; a[j+1] = t } return (n % 2) ? a[(n+1)/2] : (a[n/2] + a[n/2+1]) / 2 }
{ k = $kc[1]; for (i = 2; i <= nk; i++) k = k OFS $kc[i]; if (!(k in it)) o[++n] = k; it[k]++; for (c = F; c <= L; c++) v[k, c] = v[k, c] " " $c }
END { for (i = 1; i <= n; i++) { k = o[i]; m = it[k]
    if (N && m < N) for (c = F; c <= L; c++) for (z = m; z < N; z++) v[k, c] = v[k, c] " 0"
    printf "%s\t%d", k, (N ? N : m); for (c = F; c <= L; c++) printf "\t%g", med(v[k, c]); printf "\n" } }
