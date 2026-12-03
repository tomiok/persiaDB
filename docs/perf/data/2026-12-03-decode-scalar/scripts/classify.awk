# Classify perf self-time symbols into cost categories (ROADMAP 15.2.30). Input: a perf report list; output one CSV line.
function cat_of(s) {
  if (s ~ /collect_where/) return "collect";
  if (s ~ /score_block|bounded_norm|score_one|score_run|get_held|Pass>::consider|Zip<core::slice::iter::Chunks|Matcher>::score$|TermScorer|block_wand_single_scorer|Bm25|fieldnorm::reader::FieldNormReader>::fieldnorm/) return "score";
  if (s ~ /TopK|BinaryHeap|sift_down|collect_segment_top_k|TopN|ComparableDoc|smallsort|select_nth/) return "heap";
  if (s ~ /field_blocks|shallow_advance|block_bound|block_max_score|read_block_info|SkipReader/) return "bound";
  if (s ~ /read_postings_block|read_packed_block|read_postings_tail|load_freqs|load_block|read_run_into|Postings>::entry|Postings>::extent|Postings>::advance|Postings>::load|block_take|stream::|Stream>|Cursor>|cache::|hashbrown|sip::|hash_one|Segment>::stream|ZSTD|zstd|crc32|bitpacking|BitPacker|vint|split_into_skips|BlockSegmentPostings|read_block_postings|SegmentPostings/) return "decode";
  if (s ~ /FstRef|terms::|InfoReader|Fst<|TermInfoStore|term_info|FieldNormReaders>::get_field|inverted_index/) return "dict";
  if (s ~ /CollectionViews|exec::|Execution|rayon|crossbeam|futex|lock_contended|Mutex|pthread|Latch|merge_fruits|searcher::Searcher>::search|Weight|for_each/) return "exec";
  if (s ~ /page_hits|Segment>::record|Segment>::document|Projection|response|base64url|serde|json|search_json|request::|Search>::|from_json|store::|StoreReader|CheckpointBlock|Decompressor|CompactDoc|Document|DocAddress|deserialize|from_utf8|lru::|Tantivy>::ids|get_document/) return "page";
  if (s ~ /malloc|free|realloc|memmove|memset|memcpy|cfree|alloc_shim|RawVec/) return "alloc";
  return "other";
}
/^# Samples:/ { samples=$3 }
/^# Event count/ { events=$5 }
/^ *[0-9.]+%/ { pct=$1; sub(/%/,"",pct); sym=$0; sub(/^ *[0-9.]+% *\[\.\] */,"",sym); c=cat_of(sym); share[c]+=pct; total+=pct }
END { printf "%s,%s,%s,%s,%.2f", label, samples, events, total, total; n=split("score heap collect decode bound dict exec page alloc other", cats, " "); for (i=1;i<=n;i++) printf ",%.2f", share[cats[i]]+0; printf "\n" }
