#!/bin/sh
# 15.2.14: period-weighted inclusive share of raw frame patterns (each counted once per sample if any frame of the
# sample's stack contains it; inlined frames included). Usage: incl14.sh <perf script output> -> share, pattern
awk '
BEGIN {
  n = split("ForBuf>::get_slow|get_slow|unpack|decode_into|__memset_avx2_unaligned_erms|with_block|top_sorted|consider<|compare_local|lead_column|block_loses|collect_where|FacetCounter|ords_into|keywords<|KeywordOrds|SegmentKeys|touch|lock_contended|BlockCache>::get_item|WordMatcher|Postings>::advance|load_freqs|bounded_norm|TopK|RoaringBitmap|roaring::|sort_values|keyword_bytes|FacetCounter>::merge|FacetCounter>::finish|db::search::{impl#2}::collect|Searched|base64url|search_json|serde_json|sift_down|malloc|cfree|_int_free", p, "|")
}
/^[ \t]*[0-9]+[ \t]*$/ { flush(); per = $1 + 0; have = 1; next }
/^[ \t]+[0-9a-f]+ / { st[++m] = $0; next }
function flush(   i, k) {
  if (!have) return
  total += per
  for (k = 1; k <= n; k++) for (i = 1; i <= m; i++) if (index(st[i], p[k])) { inc[k] += per; break }
  m = 0; have = 0
}
END { flush(); printf "total %d\n", total; for (k = 1; k <= n; k++) printf "%7.2f%%  %s\n", 100*inc[k]/total, p[k] }' "$1"
