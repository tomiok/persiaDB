# 15.2.49: one run file's cold pass by row (kind/variant): latencies, disk requests, block-cache misses and, for an
# instrumented side, the ranged reads' time. Input: the slurped lines of one run file (the first is the open); the
# environment variable PASS picks the pass of a file with several (default 0, the cold one).
def pct(p): sort | .[((length * p) | ceil) - 1];
def r3: . * 1000 | round / 1000;
.[1:] | map(select(.id != null and (.pass // 0) == ($ENV.PASS // "0" | tonumber))) | group_by((.id | split("-")[0]) + "/" + .variant) | map({
  row: ((.[0].id | split("-")[0]) + "/" + .[0].variant), first_seq: .[0].seq, n: length,
  p50: (map(.ms) | pct(0.5) | r3), p99: (map(.ms) | pct(0.99) | r3), max: (map(.ms) | max | r3), sum_ms: (map(.ms) | add | r3),
  reqs: (map(.disk[0]) | add), kib: (map(.disk[2]) | add / 2), disk_ms: (map(.disk[3]) | add),
  q_with_io: (map(select(.disk[0] > 0 or .majflt > 0)) | length),
  misses: (map(.misses) | add), hits: (map(.hits) | add), majflt: (map(.majflt) | add),
  blocks: (map(.reads // [] | length) | add),
  read_ms: (map(.reads // [] | map(.[7]) | add // 0) | add / 1e6 | r3),
  decode_ms: (map(.reads // [] | map(.[8]) | add // 0) | add / 1e6 | r3)
}) | sort_by(.first_seq)
