# 15.2.49: medians (min-max) of the open and the first query by side and temperature, from the first line of each
# run file of a run49.sh label. Input: slurped lines {side,temp,r} (scripts/collect49.sh).
def med: sort | if length == 0 then null else (if length % 2 == 1 then .[length/2|floor] else (.[length/2-1] + .[length/2]) / 2 end) end;
def r1: . * 10 | round / 10;
group_by(.side + " " + .temp) | map({
  side: .[0].side, temp: .[0].temp, n: length,
  open_ms: (map(.r.open_ms) | med), open_min: (map(.r.open_ms) | min), open_max: (map(.r.open_ms) | max),
  open_reqs: (map(.r.open_disk[0]) | med), open_kib: (map(.r.open_disk[2] / 2) | med), open_majflt: (map(.r.open_majflt) | med),
  first_ms: (map(.r.first_query_ms) | med), first_min: (map(.r.first_query_ms) | min), first_max: (map(.r.first_query_ms) | max),
  first_reqs: (map(.r.first.disk[0]) | med), first_kib: (map(.r.first.disk[2] / 2) | med), first_disk_ms: (map(.r.first.disk[3]) | med),
  first_misses: (map(.r.first.misses) | med), first_majflt: (map(.r.first.majflt) | med),
  first_blocks: (map(.r.reads // [] | length) | med),
  first_read_ms: (map(.r.reads // [] | map(.[7]) | add // 0 | . / 1e6) | med | r1),
  first_decode_ms: (map(.r.reads // [] | map(.[8]) | add // 0 | . / 1e6) | med | r1),
  rss_open_kb: (map(.r.rss_open // [null,null,null] | .[0]) | map(select(. != null)) | med), anon_open_kb: (map(.r.rss_open // [null,null,null] | .[1]) | map(select(. != null)) | med), file_open_kb: (map(.r.rss_open // [null,null,null] | .[2]) | map(select(. != null)) | med),
  rss_first_kb: (map(.r.rss_first // [null,null,null] | .[0]) | map(select(. != null)) | med), anon_first_kb: (map(.r.rss_first // [null,null,null] | .[1]) | map(select(. != null)) | med), file_first_kb: (map(.r.rss_first // [null,null,null] | .[2]) | map(select(. != null)) | med)
})
