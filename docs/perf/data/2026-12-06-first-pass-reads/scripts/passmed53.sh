#!/bin/sh
# 15.2.53 (passmed49.sh with T=t53): medians over a label's iterations of each row's pass49.jq summary, by side and temperature.
# Usage: passmed49.sh <label>   (prints TSV: side temp iters row n p50 p99 max sum_ms reqs kib disk_ms q_with_io misses majflt blocks read_ms decode_ms)
T=/tmp/persia-wave8/t53
for f in $T/runs/$1/*-pass*-*.jsonl; do
  b=$(basename $f .jsonl); rest=${b#*-}; temp=${rest##*-}; side=${rest%-*}
  jq -s -c --arg s "$side" --arg t "$temp" -f $T/scripts/pass49.jq $f | jq -c --arg s "$side" --arg t "$temp" '.[] | . + {side:$s,temp:$t}'
done | jq -s -r '
  def med: sort | if length % 2 == 1 then .[length/2|floor] else (.[length/2-1] + .[length/2]) / 2 end;
  group_by(.side + " " + .temp + " " + .row) | map(. as $g | {side: .[0].side, temp: .[0].temp, iters: length, row: .[0].row, first_seq: .[0].first_seq, n: .[0].n}
    + ([ "p50","p99","max","sum_ms","reqs","kib","disk_ms","q_with_io","misses","majflt","blocks","read_ms","decode_ms" ] | map({key: ., value: (. as $k | $g | map(.[$k]) | med | . * 1000 | round / 1000)}) | from_entries))
  | sort_by(.side, .temp, .first_seq) | .[] | [.side,.temp,.iters,.row,.n,.p50,.p99,.max,.sum_ms,.reqs,.kib,.disk_ms,.q_with_io,.misses,.majflt,.blocks,.read_ms,.decode_ms] | @tsv'
