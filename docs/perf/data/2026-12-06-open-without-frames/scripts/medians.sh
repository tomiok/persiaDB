#!/bin/sh
# Criterion medians (and 95 % CI) of baselines `before` and `after` under a CRITERION_HOME, one row per bench.
H=${1:?criterion home}
find $H -path '*/before/estimates.json' | sort | while read f; do
  d=$(dirname $(dirname $f)); a=$d/after/estimates.json; name=${d#$H/}
  b=$(jq -r '.median | "\(.point_estimate) \(.confidence_interval.lower_bound) \(.confidence_interval.upper_bound)"' $f)
  h=$(jq -r '.median | "\(.point_estimate) \(.confidence_interval.lower_bound) \(.confidence_interval.upper_bound)"' $a 2>/dev/null)
  echo "$name $b $h" | awk '{u=1e6; unit="ms"; if ($2<1e6) {u=1e3; unit="us"}; printf "%-45s before %9.3f (%.3f-%.3f) after %9.3f (%.3f-%.3f) %s  %+.1f%%\n", $1, $2/u, $3/u, $4/u, $5/u, $6/u, $7/u, unit, 100*($5-$2)/$2}'
done
