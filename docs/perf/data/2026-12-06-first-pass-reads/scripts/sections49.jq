# 15.2.49: the ranged block reads of one instrumented run file by row and section: blocks, KiB, pread ms, decode ms,
# and how many queries read the section. Input: the slurped lines of one run file.
def r2: . * 100 | round / 100;
([.[0] | {row: "first query", reads: .reads}] + (.[1:] | map({row: ((.id | split("-")[0]) + "/" + .variant), reads: .reads})))
| group_by(.row) | map(. as $g | {row: .[0].row, queries: length} + {sections: ([$g[] | .reads | map(.[1]) | unique | .[]] | group_by(.) | map({key: .[0], value: length}) | from_entries) }
  + {by: ([$g[].reads[]] | group_by(.[1]) | map({section: .[0][1], blocks: length, kib: (map(.[6]) | add / 1024 | r2), read_ms: (map(.[7]) | add / 1e6 | r2), decode_ms: (map(.[8]) | add / 1e6 | r2)}))})
| .[] | .row as $r | .queries as $q | .sections as $s | .by[] | [$r, $q, .section, $s[.section], .blocks, .kib, .read_ms, .decode_ms] | @tsv
