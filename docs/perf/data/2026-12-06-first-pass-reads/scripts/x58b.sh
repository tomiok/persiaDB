#!/bin/sh
# 15.2.56, after final58.sh: criterion's search_suite again, because two runs per side do not separate the sides
# (one binary's two medians of a row differ by up to 29 %): four more runs per side as built and four more aligned,
# old, head, head, old, twice, in final58.sh's criterion home (baselines s7 to s14 and sa5 to sa12). The table
# gives every run of the session's sixteen and of final58.sh's ten, per row, and each side's median.
# Usage: systemd-inhibit --what=idle:sleep x58b.sh
set -u
T=/tmp/persia-wave8/t49; O=$T/final58; B=$O/bin; S=$T/scripts
fail() { echo "STOP: $*"; exit 1; }
(cd $B && sha256sum -c --quiet $O/SHA256SUMS) || fail "binaries changed"
export CRITERION_HOME=$T/crit-final58; [ -d $CRITERION_HOME ] || fail "no $CRITERION_HOME"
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
med() { sort -n | awk '{v[NR]=$1} END {if (NR % 2) printf "%.3f", v[(NR+1)/2]; else printf "%.3f", (v[NR/2] + v[NR/2+1]) / 2}'; }
table() { # prefix (s or sa)
  for f in $(find $CRITERION_HOME -name estimates.json -path "*/${1}1-old/*" | sort); do
    d=$(dirname $(dirname $f)); row=${d#$CRITERION_HOME/}
    for side in old main head; do
      v=$(k=1; while [ $k -le 14 ]; do e=$d/$1$k-$side/estimates.json; [ -e $e ] && jq -r ".median.point_estimate / 1000" $e; k=$((k+1)); done)
      [ -n "$v" ] && printf '%s\t%s\t%s\t%s\t%s\n' "$row" $side "$(echo "$v" | wc -l)" "$(echo "$v" | med)" "$(echo "$v" | awk '{printf "%.1f ", $1}' | sed 's/ $//')"
    done
  done
}
{ echo "as built: row, side, runs, median of the runs' medians (us), the runs' medians in the order taken"; table s
  echo "aligned: the same"; table sa; } | tee $O/search-table-all.txt
echo "$(date -Is) X58B OK"
