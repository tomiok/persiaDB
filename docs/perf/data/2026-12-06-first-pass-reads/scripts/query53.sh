#!/bin/sh
# 15.2.53 step 1: one run file (any side, instrumented or not) to one TSV line per query of the cold pass:
# iter side seq row ms requests sectors misses. Usage: query53.sh <file.jsonl>
f=$1; b=$(basename $f .jsonl); iter=${b%%-*}; rest=${b#*-}; side=${rest%-*}
jq -r --arg it "$iter" --arg sd "$side" '
  select(.seq != null and (.pass // 0) == 0)
  | [$it, $sd, .seq, ((.id | split("-")[0]) + "/" + .variant), .ms, .disk[0], .disk[2], .misses] | @tsv' $f
