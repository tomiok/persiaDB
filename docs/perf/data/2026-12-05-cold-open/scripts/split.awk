# t12: classify folded cold-open stacks (inferno-collapse-perf, weights in cycles) into the open's steps.
{
  w = $NF; s = $0; sub(/ [0-9]+$/, "", s); total += w
  if (s ~ /search_json/) b = "q  first query";
  else if (s !~ /Db>::open_at/) b = "z  outside the open (loader, close, exit)";
  else if (s ~ /fst_check::check/) b = "s1 FST structure check (fst_check)";
  else if (s ~ /open_with_cache/ && s ~ /(fst::|[Rr]oaring)/) b = "s2 FST value walk (check_fst_values, IdMap roaring)";
  else if (s ~ /open_with_cache/ && s ~ /crc32c/) b = "s3 section/table/block CRCs in Segment::open";
  else if (s ~ /open_with_cache/) b = "s4 Segment::open, other (records block decode, footer, tables)";
  else if (s ~ /read_frame_source/ && s ~ /crc32c/) b = "f1 frame CRC (Frame::decode)";
  else if (s ~ /read_frame_source/ && s ~ /(memset|resize|finish_grow|malloc|sysmalloc|__mmap)/) b = "f2 frame buffer alloc+zero (incl. its page faults)";
  else if (s ~ /read_frame_source/ && s ~ /(pread|read_exact_at)/) b = "f3 frame pread (kernel copy, readahead)";
  else if (s ~ /read_frame_source/) b = "f4 frame read, other";
  else if (s ~ /Container>::open_located/) b = "c  Container::open (recovery, fdatasync)";
  else b = "o  open, other";
  sum[b] += w
}
END {
  for (b in sum) { if (b !~ /^[qz]/) open += sum[b] }
  for (b in sum) printf "%-62s %14d %6.2f%% of all %6.2f%% of open\n", b, sum[b], 100*sum[b]/total, (b ~ /^[qz]/) ? 0 : 100*sum[b]/open
  printf "%-62s %14d\n", "TOTAL (all cycles of cold_open-fp-he)", total
  printf "%-62s %14d\n", "OPEN (within Db::open_at)", open
}
