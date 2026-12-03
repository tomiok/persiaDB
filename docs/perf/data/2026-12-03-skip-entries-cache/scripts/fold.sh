#!/bin/sh
# 15.2.38: folds a frame-pointer call-graph record (perf script, inlined frames kept) into (a) inclusive shares of
# named functions and (b) for the samples inside the block cache (`get_item` on the stack), the three engine frames
# above the cache's plumbing that asked for the block. Usage: fold.sh <record.data>
perf script -i $1 -F comm,ip,sym 2>/dev/null | awk '
function name(s) { sub(/^[ \t]+[0-9a-f]+ /, "", s); sub(/ \(inlined\)$/, "", s); sub(/<.*$/, "", s); return s }
function plumbing(f) { return f ~ /^(branch|block|load|read|reader|read_into|u64_at|with_reader|read_spanning|cached_item|map_err|and_then|map|ok_or_else|call_once|\{closure#[0-9]+\}|get|get_item|unwrap_or_else)$/ }
function flush(   i, j, k, seen, at, chain, m) {
  if (n == 0) return
  total++
  delete seen
  for (i = 1; i <= n; i++) for (k in want) if (fr[i] == k && !seen[k]) { seen[k] = 1; inc[k]++ }
  at = 0
  for (i = 1; i <= n; i++) if (fr[i] == "get_item") { at = i; break }
  if (at) {
    cache++; chain = ""; m = 0
    for (j = at + 1; j <= n && m < 3; j++) if (!plumbing(fr[j])) { chain = chain (m ? " < " : "") fr[j]; m++ }
    by[chain]++
  }
  n = 0
}
BEGIN { split("load_entries read_entry check_pairs parse_entry get_item touch compact lock_contended hash_one write retain shallow_advance shallow_inner field_blocks load_block load_freqs extent page_hits id_of identity try_reserve last_of_unread reader", w, " "); for (i in w) want[w[i]] = 1 }
/^[^ \t]/ { flush(); next }
/^[ \t]+[0-9a-f]+ / { fr[++n] = name($0); next }
END {
  flush()
  printf "samples %d, with get_item on the stack %d (%.2f%%)\n", total, cache, 100*cache/total
  print "--- inclusive share (the function on the stack, inlined frames included)"
  for (k in inc) printf "%7.2f%%  %s\n", 100*inc[k]/total, k | "sort -rn"
  close("sort -rn")
  print "--- samples under get_item, by the frames that asked (share of all samples)"
  for (c in by) printf "%7.2f%%  %s\n", 100*by[c]/total, c | "sort -rn"
  close("sort -rn")
}'
