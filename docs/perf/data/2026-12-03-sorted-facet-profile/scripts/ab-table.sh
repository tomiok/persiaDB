#!/bin/sh
# Means (µs) per bench of each A/B run in <criterion home>, columns in the order given. Usage: ab-table.sh <home> <baseline>...
H=$1; shift
cd $H && find . -name benchmark.json -path '*/new/*' | sed 's#/new/benchmark.json##' | sort | while read d; do
  id=$(jq -r .full_id $d/new/benchmark.json); line="$id"
  for b in "$@"; do m=$(jq .mean.point_estimate $d/$b/estimates.json 2>/dev/null); line="$line,$(awk -v m=${m:-0} 'BEGIN{printf "%.3f", m/1000}')"; done
  echo "$line"
done
