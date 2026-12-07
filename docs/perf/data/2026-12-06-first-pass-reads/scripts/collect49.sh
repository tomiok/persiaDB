#!/bin/sh
# 15.2.49: the first line (open and first query) of every run file of a label, as {side,temp,iter,r} lines.
# Usage: collect49.sh <label>
T=/tmp/persia-wave8/t49
for f in $T/runs/$1/*.jsonl; do
  b=$(basename $f .jsonl); iter=${b%%-*}; rest=${b#*-}; temp=${rest##*-}; side=${rest%-*}
  head -1 $f | jq -c --arg s "$side" --arg t "$temp" --argjson i "$iter" '{side:$s,temp:$t,iter:$i,r:.}'
done
