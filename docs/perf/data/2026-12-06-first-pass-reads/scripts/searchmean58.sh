#!/bin/sh
# 15.2.56, after the review of #172: criterion's search_suite runs of final58.sh and x58b.sh again, read from the
# same criterion home (no new run), with one method for every difference: the mean of a side's runs, each run
# being criterion's median estimate, in us to three decimals. Per row and build: each side's runs, their mean,
# and the head's mean against old's in per cent; then the same over the first session's runs alone (final58.sh's:
# two a side, baselines s1 to s6 and sa1 to sa4), which is what final58.out and search-table.txt hold.
# Reads only. Usage: searchmean58.sh [criterion home] > search-table-means.txt
set -u
C=${1:-/tmp/persia-wave8/t49/crit-final58}
[ -d "$C/search_suite" ] || { echo "STOP: no $C/search_suite" >&2; exit 1; }
runs() { # row dir, prefix, side, last baseline number: the runs' medians in us, in the order taken
  k=1; while [ $k -le $4 ]; do e=$1/$2$k-$3/estimates.json; [ -e $e ] && jq -r '.median.point_estimate / 1000' $e; k=$((k+1)); done
}
table() { # prefix (s or sa), last baseline number
  for d in $(find $C/search_suite -mindepth 1 -maxdepth 1 -type d | sort); do
    row=search_suite/$(basename $d); mo=; mh=
    for side in old main head; do
      v=$(runs $d $1 $side $2); [ -n "$v" ] || continue
      m=$(echo "$v" | awk '{s += $1} END {printf "%.3f", s / NR}')
      [ $side = old ] && mo=$m; [ $side = head ] && mh=$m
      printf '%s\t%s\t%s\t%s\t%s\n' "$row" $side "$(echo "$v" | wc -l)" "$m" "$(echo "$v" | awk '{printf "%.3f ", $1}' | sed 's/ $//')"
    done
    awk -v r="$row" -v o="$mo" -v h="$mh" 'BEGIN {printf "%s\thead/old\t\t%+.2f %%\n", r, (h / o - 1) * 100}'
  done
}
echo "row, side, runs, mean of the runs' medians (us), the runs' medians in the order taken (us); then the head's mean over old's"
echo "(a mean is of the estimates as criterion wrote them, so one recomputed from the three decimals printed can differ by 0.001)"
echo "as built, all runs (s1 to s14)"; table s 14
echo "aligned, all runs (sa1 to sa12)"; table sa 12
echo "as built, the first session's runs alone (s1 to s6)"; table s 6
echo "aligned, the first session's runs alone (sa1 to sa4)"; table sa 4
