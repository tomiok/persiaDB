#!/bin/sh
# 15.2.53 step 1: one run file of the read log (run53.sh's <iter>-<side>-<temp>.jsonl) flattened to one TSV line per
# record: iter side seq row tag kind field index last segment start len read_ns decode_ns at_ns probe pre0..3 post0..3
# (seq -1, row "first" for the open's line: the open and the first query; reads before the first query are taken
# away by the driver, so that line holds the first query's records). A record of 15.2.49's log (instr49.diff: ten
# fields, no last block, no probes) is read in its own layout, with last = index and the probes 0.
# Usage: flat53.sh <file.jsonl>
f=$1; b=$(basename $f .jsonl); iter=${b%%-*}; rest=${b#*-}; side=${rest%-*}
jq -r --arg it "$iter" --arg sd "$side" '
  select(.reads != null)
  | (if .seq == null then -1 else .seq end) as $seq
  | (if .seq == null then "first" else ((.id | split("-")[0]) + "/" + .variant) end) as $row
  | .reads[]
  | (if length == 10 then [.[0], .[1], .[2], .[3], .[3], .[4], .[5], .[6], .[7], .[8], .[9], 0, [0,0,0,0], [0,0,0,0]] else . end)
  | [$it, $sd, $seq, $row, .[0], .[1], .[2], .[3], .[4], .[5], .[6], .[7], .[8], .[9], .[10], .[11],
     .[12][0], .[12][1], .[12][2], .[12][3], .[13][0], .[13][1], .[13][2], .[13][3]] | @tsv' $f
