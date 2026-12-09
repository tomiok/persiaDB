#!/bin/sh
# 15.2.56, cycles by line: one side's relinks measured in two sets of sessions, from two tables of layouts61.sh
# (tag, side, runs, cycles, ...). Over the tags s1 to s<n> both tables hold for the side: their number, the mean of
# the cycles in each table, the second over the first in per cent, the mean and the standard deviation (n - 1) of
# the relinks' own differences in per cent, the correlation of the cycles and of the decoder's share between the
# two tables; then the same without the tag given as the fourth argument, if any. Nothing is run.
# Usage: repeat61.sh <first table> <second table> <side> [tag to leave out]
# Corrected after its runs, from the review of #173 (2026-12-08): the row without the tag also needs three relinks,
# else it stops non-zero. The committed layouts-old-repeat.txt is unchanged (byte for byte).
# Corrected again, from the second review of #173 (2026-12-09): a tag to leave out that is not a relink of the side
# in both tables stops it non-zero (it printed the full row again, labelled "without" the tag). The committed
# layouts-old-repeat.txt is unchanged (byte for byte).
set -u
A=${1:?first table}; B=${2:?second table}; SIDE=${3:?side}; OUT=${4:-}
for f in "$A" "$B"; do [ -s "$f" ] || { echo "STOP: no $f" >&2; exit 1; }; done
awk -F'\t' -v side=$SIDE -v out="$OUT" '
  FNR == NR { if ($2 == side && $1 ~ /^s[1-9]/) { a[$1] = $4; sa[$1] = $8 } next }
  $2 == side && ($1 in a) { tag[++n] = $1; b[$1] = $4; sb[$1] = $8 }
  function r(x, y, skip,    i, t, m, sx, sy, sxx, syy, sxy) { for (i = 1; i <= n; i++) { t = tag[i]; if (t == skip) continue; m++; sx += x[t]; sy += y[t]; sxx += x[t] ^ 2; syy += y[t] ^ 2; sxy += x[t] * y[t] }
    return (m * sxy - sx * sy) / sqrt((m * sxx - sx * sx) * (m * syy - sy * sy)) }
  function line(skip,    i, t, m, ma, mb, d, s, ss) { for (i = 1; i <= n; i++) { t = tag[i]; if (t == skip) continue; m++; ma += a[t]; mb += b[t]; d = (b[t] / a[t] - 1) * 100; s += d; ss += d * d }
    printf "%s\t%d relinks%s\tmean %.0f\tmean %.0f\t%+.2f %%\ttheir own differences: mean %+.2f %%, sd %.2f %%\tr of the cycles %.3f\tr of the decoder share %.3f\n", side, m, skip == "" ? "" : " (without " skip ")", ma / m, mb / m, (mb / ma - 1) * 100, s / m, sqrt((ss - s * s / m) / (m - 1)), r(a, b, skip), r(sa, sb, skip) }
  END { if (n < 3) { print "STOP: fewer than three relinks of " side " in both tables" > "/dev/stderr"; exit 1 }
    for (i = 1; i <= n; i++) if (tag[i] != out) m++
    if (out != "" && m == n) { print "STOP: " out " is not a relink of " side " in both tables" > "/dev/stderr"; exit 1 }
    if (out != "" && m < 3) { print "STOP: fewer than three relinks of " side " in both tables without " out > "/dev/stderr"; exit 1 }
    line(""); if (out != "") line(out) }' "$A" "$B"
