#!/bin/sh
# 15.2.49: one instrumented run file's ranged reads as TSV: seq (-1 the first query), row, ms of the query, section,
# field, block, segment base offset, start in the segment, length, pread ns, decode ns, ns since the log's epoch.
# Usage: flat49.sh <run file>
jq -r 'if .seq == null then {seq: -1, row: "first", ms: .first_query_ms, reads: .reads} else {seq: .seq, row: ((.id | split("-")[0]) + "/" + .variant), ms: .ms, reads: .reads} end
  | . as $q | .reads[] | [$q.seq, $q.row, $q.ms, .[1], .[2], .[3], .[4], .[5], .[6], .[7], .[8], .[9]] | @tsv' "$1"
