#!/bin/sh
# 15.2.56, after final58.sh: criterion's search_suite again, because two runs per side do not separate the sides
# (one binary's two medians of a row differ by up to 29 %): four more runs per side as built and four more aligned,
# old, head, head, old, twice, in final58.sh's criterion home (baselines s7 to s14 and sa5 to sa12). The table
# gives every run of the session's sixteen and of final58.sh's ten, per row, and each side's median.
# Usage: systemd-inhibit --what=idle:sleep x58b.sh
# Corrected after the run, from the last review round of #172 (2026-12-08); the run was not made again, and
# search-table-all.txt is the run's (but for the space at the end of its lines, removed earlier in that review).
# Before: the table left out, without a word, a baseline that was not in the criterion home, so a side's median
# could be of fewer runs than the session took. Now the session's runs are named (which side ran which baseline,
# here and in final58.sh) and every one of them is required for each of the nine rows, as one JSON document with
# a median above zero: final58.sh's ten before the first run, all twenty-six after the last, and none of this
# session's sixteen in the home before it starts. A baseline that is missing, a row the table does not know, or
# a table that cannot be made or written stops the script with a non-zero status, and the table file is replaced
# only by a whole table. The rows are named in the order of search-table-all.txt, whatever the locale.
set -u
T=/tmp/persia-wave8/t49; O=$T/final58; B=$O/bin; S=$T/scripts
fail() { echo "STOP: $*"; exit 1; }
(cd $B && sha256sum -c --quiet $O/SHA256SUMS) || fail "binaries changed"
export CRITERION_HOME=$T/crit-final58; [ -d $CRITERION_HOME ] || fail "no $CRITERION_HOME"
med() { sort -n | awk '{v[NR]=$1} END {if (NR % 2) printf "%.3f", v[(NR+1)/2]; else printf "%.3f", (v[NR/2] + v[NR/2+1]) / 2}'; }
side_of() { # prefix, baseline number: the side that ran it
  case $1$2 in
    s1|s4|s7|s10|s11|s14) echo old;; s2|s5) echo main;; s3|s6|s8|s9|s12|s13) echo head;;
    sa1|sa4|sa5|sa8|sa9|sa12) echo old;; sa2|sa3|sa6|sa7|sa10|sa11) echo head;;
    *) echo "STOP: no baseline $1$2 in this session" >&2; return 1;;
  esac
}
ROWS="and explain_filtered explain facets filtered or phrase sorted term" # the order of search-table-all.txt
rows() { for r in $ROWS; do echo $CRITERION_HOME/search_suite/$r; done; } # the suite's nine rows, each a directory of baselines
check() { # prefix, last baseline number: every run of the series up to it has a median, for each row
  for x in $CRITERION_HOME/search_suite/*/; do case " $ROWS " in *" $(basename $x) "*) ;; *) fail "a row the table does not know: $x";; esac; done
  for d in $(rows); do
    k=1; while [ $k -le $2 ]; do s=$(side_of $1 $k) || exit 1; e=$d/$1$k-$s/estimates.json
      jq -e -s 'length == 1 and (.[0].median.point_estimate | type == "number" and . > 0 and . < 1e15)' $e > /dev/null || fail "missing or without a median: $e"
      k=$((k+1)); done
  done
}
check s 6 || exit 1; check sa 4 || exit 1 # final58.sh's baselines, before sixteen runs are spent
for d in $(rows); do for b in s7-old s8-head s9-head s10-old s11-old s12-head s13-head s14-old sa5-old sa6-head sa7-head sa8-old sa9-old sa10-head sa11-head sa12-old; do
  [ ! -e $d/$b ] || fail "a baseline of this session is already in the home, from an earlier attempt: $d/$b"; done; done
i=0; while :; do l=$(cut -d' ' -f1 /proc/loadavg); busy=$(pgrep -x 'cargo|rustc|rust-analyzer|clippy-driver' | wc -l); [ "$busy" = 0 ] && awk "BEGIN{exit !($l < 1.0)}" && break; i=$((i+1)); [ $i -gt 360 ] && fail "not quiet"; sleep 5; done
echo "$(date -Is) x58b start"
k=6; for side in old head head old old head head old; do k=$((k+1))
  $S/state49.sh "before inline search $side $k" > /dev/null || fail state
  $B/$side/search --bench 'search_suite' --save-baseline s$k-$side --noplot > $O/search-$k-$side.log 2>&1 || fail "search $side"
  $S/state49.sh "after inline search $side $k" > /dev/null || fail state
done
k=4; for side in old head head old old head head old; do k=$((k+1))
  $S/state49.sh "before inline search aligned $side $k" > /dev/null || fail state
  $B/$side/search-aligned --bench 'search_suite' --save-baseline sa$k-$side --noplot > $O/search-aligned-$k-$side.log 2>&1 || fail "search aligned $side"
  $S/state49.sh "after inline search aligned $side $k" > /dev/null || fail state
done
table() { # prefix (s or sa), last baseline number
  for d in $(rows); do
    row=${d#$CRITERION_HOME/}
    for side in old main head; do
      v=$(k=1; while [ $k -le $2 ]; do s=$(side_of $1 $k) || exit 1; if [ $s = $side ]; then jq -r ".median.point_estimate / 1000" $d/$1$k-$side/estimates.json || exit 1; fi; k=$((k+1)); done) || return 1
      [ -n "$v" ] && printf '%s\t%s\t%s\t%s\t%s\n' "$row" $side "$(echo "$v" | wc -l)" "$(echo "$v" | med)" "$(echo "$v" | awk '{printf "%.1f ", $1}' | sed 's/ $//')"
    done
  done
}
check s 14 || exit 1; check sa 12 || exit 1
{ echo "as built: row, side, runs, median of the runs' medians (us), the runs' medians in the order taken"; table s 14 && echo "aligned: the same" && table sa 12; } > $O/search-table-all.txt.tmp || fail "the table could not be made"
mv $O/search-table-all.txt.tmp $O/search-table-all.txt && cat $O/search-table-all.txt || fail "the table could not be written"
echo "$(date -Is) X58B OK"
