# 15.2.49: classify folded stacks (inferno-collapse-perf, weights in cycles) of first_pass-fp-base cold runs (the open,
# the first query, then the term, and and phrase rows of the cold pass). Derived from 15.2.43's split43.awk. Kernel
# frames are unresolved (kptr_restrict 1), so a kernel sample counts under its user-space caller. On-CPU cycles only:
# the time a read waits for the disk is not here (the driver's wall clock minus these is the wait).
{
  w = $NF; s = $0; sub(/ [0-9]+$/, "", s); total += w
  if (s ~ /search_json/) {
    if (s ~ /fst_check/) b = "q1 search: FST check at first use";
    else if (s ~ /read_block/ && s ~ /Source>::read/) b = "b1 search: block read from the source (pread: syscall, kernel copy, page cache; buffer)";
    else if (s ~ /read_block/ && s ~ /crc32c/) b = "b2 search: block CRC (read-only: with the mapping's page faults)";
    else if (s ~ /read_block/ && s ~ /decode_block/) b = "b3 search: block decode other (zstd, copy; read-only: with page faults)";
    else if (s ~ /read_block/) b = "b4 search: block read, other";
    else b = "q2 search: everything else (matching, scoring, cache lookups, the page)";
  }
  else if (s ~ /Db>::open_at/) b = "o  Db::open";
  else b = "z  outside the open and the searches (loader, the driver's probes, close, exit)";
  sum[b] += w
}
END {
  for (b in sum) { if (b ~ /^[qb]/) q += sum[b] }
  for (b in sum) printf "%-95s %14d %6.2f%% of all %6.2f%% of search\n", b, sum[b], 100*sum[b]/total, (b ~ /^[qb]/) ? 100*sum[b]/q : 0
  printf "%-95s %14d\n", "TOTAL (all cycles of first_pass-fp-base)", total
  printf "%-95s %14d\n", "SEARCH (within search_json)", q
}
