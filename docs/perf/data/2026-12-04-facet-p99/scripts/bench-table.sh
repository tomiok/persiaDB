#!/bin/sh
# Means (µs) per bench in <criterion home> for the baselines given, then each baseline after the first against the
# first (%). Usage: bench-table.sh <home> <baseline>...
H=$1; shift
cd $H && find . -name benchmark.json -path "*/$1/*" | sed "s#/$1/benchmark.json##" | sort | while read d; do
  id=$(jq -r .full_id $d/$1/benchmark.json); line="$id"; first=""
  for b in "$@"; do m=$(jq .mean.point_estimate $d/$b/estimates.json 2>/dev/null); m=${m:-0}
    line="$line | $(awk -v m=$m 'BEGIN{printf "%.3f", m/1000}')"
    if [ -z "$first" ]; then first=$m; else line="$line ($(awk -v a=$first -v b=$m 'BEGIN{ if (a>0) printf "%+.1f%%", (b/a-1)*100; else printf "n/a"}'))"; fi
  done
  echo "$line"
done
