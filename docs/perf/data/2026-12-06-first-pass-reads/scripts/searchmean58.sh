#!/bin/sh
# 15.2.56, after the review of #172: criterion's search_suite runs of final58.sh and x58b.sh again, read from the
# same criterion home (no new run), with one method for every difference: the mean of a side's runs, each run
# being criterion's median estimate, in us to three decimals. Per row and build: each side's runs, their mean,
# and the head's mean against old's in per cent; then the same over the first session's runs alone (final58.sh's:
# two a side, baselines s1 to s6 and sa1 to sa4), which is what final58.out and search-table.txt hold.
# Reads only. Usage: searchmean58.sh [criterion home] > search-table-means.txt
# Corrected after search-table-means.txt was written, from the last review round of #172: a baseline that was
# not in the criterion home was left out without a word, so a side's mean could be of fewer runs than its label
# says. Now the runs of each series are named (which side ran which baseline, as final58.sh and x58b.sh took them),
# every one of them is required for each of the nine rows, as one JSON document with a median above zero, and one
# that is missing (or a row the table does not know, or no jq) stops the script with a non-zero status before any
# line of the table. On the complete home the output is, byte for byte, the file as committed.
set -u
C=${1:-/tmp/persia-wave8/t49/crit-final58}
[ -d "$C/search_suite" ] || { echo "STOP: no $C/search_suite" >&2; exit 1; }
ROWS="and explain explain_filtered facets filtered or phrase sorted term"
side_of() { # prefix, baseline number: the side that ran it
  case $1$2 in
    s1|s4|s7|s10|s11|s14) echo old;; s2|s5) echo main;; s3|s6|s8|s9|s12|s13) echo head;;
    sa1|sa4|sa5|sa8|sa9|sa12) echo old;; sa2|sa3|sa6|sa7|sa10|sa11) echo head;;
    *) echo "STOP: no baseline $1$2 in this session" >&2; exit 1;;
  esac
}
command -v jq > /dev/null || { echo "STOP: no jq on PATH" >&2; exit 1; }
for x in "$C"/search_suite/*/; do case " $ROWS " in *" $(basename "$x") "*) ;; *) echo "STOP: a row the table does not know: $x" >&2; exit 1;; esac; done
bad=0
for r in $ROWS; do for p in s sa; do
  last=14; [ $p = sa ] && last=12
  k=1; while [ $k -le $last ]; do
    s=$(side_of $p $k) || exit 1; e="$C/search_suite/$r/$p$k-$s/estimates.json"
    jq -e -s 'length == 1 and (.[0].median.point_estimate | type == "number" and . > 0)' "$e" > /dev/null 2>&1 || { echo "STOP: missing or without a median: $e" >&2; bad=1; }
    k=$((k+1))
  done
done; done
[ $bad = 0 ] || exit 1
runs() { # row dir, prefix, side, last baseline number: the runs' medians in us, in the order taken
  k=1; while [ $k -le $4 ]; do
    sd=$(side_of $2 $k) || exit 1
    if [ "$sd" = $3 ]; then jq -r '.median.point_estimate / 1000' "$1/$2$k-$3/estimates.json" || exit 1; fi
    k=$((k+1))
  done
}
table() { # prefix (s or sa), last baseline number
  for r in $ROWS; do
    d="$C/search_suite/$r"; row=search_suite/$r; mo=; mh=
    for side in old main head; do
      v=$(runs "$d" $1 $side $2) || exit 1; [ -n "$v" ] || continue
      m=$(echo "$v" | awk '{s += $1} END {printf "%.3f", s / NR}')
      [ $side = old ] && mo=$m; [ $side = head ] && mh=$m
      printf '%s\t%s\t%s\t%s\t%s\n' "$row" $side "$(echo "$v" | wc -l)" "$m" "$(echo "$v" | awk '{printf "%.3f ", $1}' | sed 's/ $//')"
    done
    [ -n "$mo" ] && [ -n "$mh" ] || { echo "STOP: $row has no run of old or of the head" >&2; exit 1; }
    awk -v r="$row" -v o="$mo" -v h="$mh" 'BEGIN {printf "%s\thead/old\t\t%+.2f %%\n", r, (h / o - 1) * 100}'
  done
}
echo "row, side, runs, mean of the runs' medians (us), the runs' medians in the order taken (us); then the head's mean over old's"
echo "(a mean is of the estimates as criterion wrote them, so one recomputed from the three decimals printed can differ by 0.001)"
echo "as built, all runs (s1 to s14)"; table s 14
echo "aligned, all runs (sa1 to sa12)"; table sa 12
echo "as built, the first session's runs alone (s1 to s6)"; table s 6
echo "aligned, the first session's runs alone (sa1 to sa4)"; table sa 4
