# 15.2.14: groups a `perf report --no-children --sort sym` self-time report into cost categories by symbol name
# (first match wins, in this order). Prints the category, its share and its symbols' count.
/^ +[0-9.]+%/ {
  pct = $1; sub(/%/, "", pct); s = $0; sub(/^ +[0-9.]+% +\[[^]]*\] +/, "", s)
  c = "other"
  if (s ~ /ForBlock>::(unpack|decode_into|raw)|for_codec|__memset/) c = "column FOR decode"
  else if (s ~ /cache::State>::touch|cache::Key|BlockCache|Mutex>::lock|futex|KeyHasher/) c = "block cache + lock"
  else if (s ~ /Stream>::(block|read_into)|Cursor|Reader>::read_(for|packed)_block|ForColumn|ForBuf|columns::/) c = "column block read (frame, buffers)"
  else if (s ~ /KeywordOrds|FacetCounter|roaring|collect_where|keywords/) c = "facet counting + match set"
  else if (s ~ /top_sorted|sort::|SegmentKeys|compare_local|TopK|BinaryHeap|top_k/) c = "sort / top-k heap"
  else if (s ~ /WordMatcher|bounded_norm|Norms|score|bm25/) c = "matcher + scoring"
  else if (s ~ /Postings|postings|read_postings|load_freqs|advance_to/) c = "postings walk"
  else if (s ~ /malloc|free|memmove|memcpy|realloc/) c = "alloc + copy"
  else if (s ~ /serde|json|base64/) c = "request / response"
  sum[c] += pct; cnt[c]++
}
END { for (c in sum) printf "%6.2f%%  %-36s (%d symbols)\n", sum[c], c, cnt[c] | "sort -rn"; }
