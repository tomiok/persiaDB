#!/bin/sh
# 15.2.56, cycles by line: a sorted49.sh set by this batch's method. Per mode: the runs a side, each side's figure
# as the mean of its runs' p50 (ms), the head's over old's in per cent, the lowest and highest run of each side,
# and in how many rounds the mean of the head's two runs is above the mean of old's two. (sortedmed58.sh gives the
# same set by the leaf's protocol: the median of the rounds' differences.) Reads only.
# Usage: sortedmean61.sh <label> <old name> <head name>
set -u
T=/tmp/persia-wave8/t49; L=${1:?label}; A=${2:?old}; H=${3:?head}; F=$T/runs/$L.tsv
[ -s $F ] || { echo "STOP: no $F" >&2; exit 1; }
for mode in rw ro; do
  awk -F'\t' -v m=$mode -v A=$A -v H=$H -v L=$L '$4 == m { s = ($3 == A) ? "o" : ($3 == H) ? "h" : ""; if (s == "") next
      sum[s] += $5; n[s]++; rs[s, $1] += $5; rn[s, $1]++; if ($1 > R) R = $1
      if (!(s in lo) || $5 < lo[s]) lo[s] = $5; if (!(s in hi) || $5 > hi[s]) hi[s] = $5 }
    END { if (!n["o"] || !n["h"]) { print "STOP: no runs of " A " or " H " in mode " m > "/dev/stderr"; exit 1 }
      for (r = 1; r <= R; r++) if (rn["o", r] && rn["h", r]) { t++; if (rs["h", r] / rn["h", r] > rs["o", r] / rn["o", r]) up++ }
      o = sum["o"] / n["o"]; h = sum["h"] / n["h"]
      printf "%s\t%s\t%s\t%s\t%d\t%d\t%.5f\t%.5f\t%+.2f %%\t%.4f-%.4f\t%.4f-%.4f\t%d of %d rounds\n", L, A, H, m, n["o"], n["h"], o, h, (h / o - 1) * 100, lo["o"], hi["o"], lo["h"], hi["h"], up, t }' $F || exit 1
done
