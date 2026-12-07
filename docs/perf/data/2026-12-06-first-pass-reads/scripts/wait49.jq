# 15.2.49: per row of one instrumented run file, how the queries' time splits: the time some ranged read was waiting
# in its source (the union of the reads' intervals: views of one search may read at the same time), the reads' summed
# decode time, and the rest. Input: the slurped lines of one run file.
def union: sort_by(.[0]) | reduce .[] as $i ({t: 0, end: 0}; if $i[0] >= .end then {t: (.t + $i[1] - $i[0]), end: $i[1]} elif $i[1] > .end then {t: (.t + $i[1] - .end), end: $i[1]} else . end) | .t;
def r1: . * 10 | round / 10;
([.[0] | {row: "first query", ms: .first_query_ms, reads: .reads}] + (.[1:] | map(select(.id != null)) | map({row: ((.id | split("-")[0]) + "/" + .variant), ms: .ms, reads: .reads})))
| map(. + {wait: ((.reads | map([.[9], .[9] + .[7]]) | union) / 1e6), dec: ((.reads | map(.[8]) | add // 0) / 1e6), summed: ((.reads | map(.[7]) | add // 0) / 1e6)})
| group_by(.row) | map({row: .[0].row, queries: length, blocks: (map(.reads | length) | add), ms: (map(.ms) | add | r1), in_read_ms: (map(.wait) | add | r1), summed_read_ms: (map(.summed) | add | r1), decode_ms: (map(.dec) | add | r1)})
| map(. + {rest_ms: (.ms - .in_read_ms - .decode_ms | r1)}) | .[] | [.row, .queries, .blocks, .ms, .in_read_ms, .summed_read_ms, .decode_ms, .rest_ms] | @tsv
