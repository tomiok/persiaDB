# 15.2.43: classify folded cold-open stacks (inferno-collapse-perf, weights in cycles) into the open's steps.
# #165's split.awk with 15.2.45's read path (reserve, then pread_append into spare capacity) and without the FST walks,
# Symbols as inferno-collapse-perf prints them for this build (short names: open_at, read_at, decode, open_located).
# which moved to the first query (ADR-0072).
{
  w = $NF; s = $0; sub(/ [0-9]+$/, "", s); total += w
  if (s ~ /search_json/ && s ~ /fst_check/) b = "q1 first query: FST check (first use)";
  else if (s ~ /search_json/) b = "q2 first query: the rest";
  else if (s !~ /(^|;)open_at(;|$)/) b = "z  outside the open (loader, close, exit)";
  else if (s ~ /open_with_cache/ && s ~ /crc32c/) b = "s3 section/table/block CRCs in Segment::open";
  else if (s ~ /open_with_cache/) b = "s4 Segment::open, other (records block decode, footer, tables)";
  else if (s ~ /read_frame_source/ && s ~ /(;decode;|;decode$|crc32c)/) b = "f1 frame CRC (Frame::decode; ro: with the mapping's page faults)";
  else if (s ~ /read_frame_source/ && s ~ /(;read_at|pread_append|append_exact_at|read_exact_at)/) b = "f3 frame pread (kernel copy, readahead, page faults of the buffer)";
  else if (s ~ /read_frame_source/ && s ~ /(try_reserve|finish_grow|malloc|sysmalloc|__mmap|memset)/) b = "f2 frame buffer reserve";
  else if (s ~ /read_frame_source/) b = "f4 frame read, other";
  else if (s ~ /open_located/) b = "c  Container::open (recovery, fdatasync)";
  else b = "o  open, other";
  sum[b] += w
}
END {
  for (b in sum) { if (b !~ /^[qz]/) open += sum[b] }
  for (b in sum) printf "%-70s %14d %6.2f%% of all %6.2f%% of open\n", b, sum[b], 100*sum[b]/total, (b ~ /^[qz]/) ? 0 : 100*sum[b]/open
  printf "%-70s %14d\n", "TOTAL (all cycles of cold_open-fp)", total
  printf "%-70s %14d\n", "OPEN (within Db::open_at)", open
}
