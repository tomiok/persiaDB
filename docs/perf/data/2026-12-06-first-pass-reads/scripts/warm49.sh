#!/bin/sh
# 15.2.49: the warm cost of a variant, from a run49.sh label whose sides ran -pass<N> on a warm page cache: per side
# and row, pass 0 (page cache warm, block cache cold) and passes 1.. together (every block from the block cache: the
# harness's warm rows): p50 and p99 over a file's queries and their summed ms, then the median and the minimum of
# each over the label's files. Usage: warm49.sh <label>   (TSV)
T=/tmp/persia-wave8/t49
for f in $T/runs/$1/*-warm.jsonl; do
  b=$(basename $f .jsonl); rest=${b#*-}; side=${rest%-warm}
  jq -s -c --arg s "$side" 'def pct(p): sort | .[((length * p) | ceil) - 1];
    map(select(.id != null)) | map(. + {row: ((.id | split("-")[0]) + "/" + .variant), part: (if .pass == 0 then "pass0" else "warm" end)})
    | group_by(.part + " " + .row) | map({side: $s, part: .[0].part, row: .[0].row, first: .[0].seq, n: length, p50: (map(.ms) | pct(0.5)), p99: (map(.ms) | pct(0.99)), sum: (map(.ms) | add), misses: (map(.misses) | add)}) | .[]' $f
done | jq -s -r 'def med: sort | if length % 2 == 1 then .[length/2|floor] else (.[length/2-1] + .[length/2]) / 2 end; def r(d): . * d | round / d;
  group_by(.side + " " + .part + " " + .row) | map({side: .[0].side, part: .[0].part, row: .[0].row, first: .[0].first, files: length, n: .[0].n,
    p50_med: (map(.p50) | med | r(10000)), p50_min: (map(.p50) | min | r(10000)), p99_med: (map(.p99) | med | r(1000)), sum_med: (map(.sum) | med | r(100)), sum_min: (map(.sum) | min | r(100)), misses: (map(.misses) | med)})
  | sort_by(.part, .first, .side) | .[] | [.part, .row, .side, .files, .n, .p50_med, .p50_min, .p99_med, .sum_med, .sum_min, .misses] | @tsv'
