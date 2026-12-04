#!/bin/sh
# t40 (15.2.15, 15.2.40): incl14b.sh of 15.2.14 with the block cache's and the column read's functions added as groups:
# (`ForColumn::bound` and `ForBuf::load` by their typed names only: a bare `bound` or `load` is another function's too.)
# period-weighted inclusive shares of groups of function names. Each frame's own name is taken alone: `Type::method`
# for `<path::Type<..> [as Trait]>::method`, the last path segment before any `<` otherwise (an inlined method keeps
# no type: `advance`). A group counts a sample once if any frame's name is one of its names.
awk '
function fname(s,   t, ty, m) {
  sub(/^[ \t]+[0-9a-f]+ /, "", s); sub(/ \(inlined\)$/, "", s)
  if (s ~ /^</) {
    m = s; sub(/^.*>::/, "", m); sub(/<.*$/, "", m)
    ty = substr(s, 2); sub(/ as .*$/, "", ty); sub(/<.*$/, "", ty); sub(/>.*$/, "", ty); sub(/^.*::/, "", ty)
    return ty "::" m
  }
  t = s; sub(/<.*$/, "", t); sub(/^.*::/, "", t); return t
}
BEGIN {
  g["ForColumn::with_block"] = "with_block|ForColumn::with_block"
  g["ForBlock::decode_into"] = "decode_into|ForBlock::decode_into"
  g["ForBlock::unpack"] = "unpack|ForBlock::unpack"
  g["get_slow (column or norms buffer)"] = "get_slow|ForBuf::get_slow|NormsCursor::get_slow"
  g["top_sorted"] = "top_sorted"
  g["consider (sort, per match)"] = "consider"
  g["collect_where (facet walk)"] = "collect_where"
  g["FacetCounter::add"] = "FacetCounter::add"
  g["ords_into"] = "ords_into|KeywordColumn::ords_into"
  g["keywords (view dictionary)"] = "keywords|SegmentView::keywords|Interruptible::keywords"
  g["State::touch"] = "touch|State::touch"
  g["Mutex::lock_contended"] = "lock_contended|Mutex::lock_contended"
  g["scoring (WordMatcher::score, bounded_norm, load_freqs)"] = "WordMatcher::score|bounded_norm|load_freqs|Postings::load_freqs"
  g["matching (WordMatcher::advance, ::next)"] = "WordMatcher::advance|WordMatcher::next"
  g["Postings::advance"] = "Postings::advance"
  g["BlockCache::get_item"] = "get_item|BlockCache::get_item"
  g["Stream::block"] = "Stream::block"
  g["ForColumn::block_range"] = "block_range|ForColumn::block_range"
  g["Stream::u64_at"] = "u64_at|Stream::u64_at"
  g["Stream::with_reader"] = "with_reader|Stream::with_reader"
  g["ForColumn::bound"] = "ForColumn::bound"
  g["ForBuf::load"] = "ForBuf::load"
  g["KeywordColumn::read"] = "KeywordColumn::read"
  g["NumericColumn::read"] = "NumericColumn::read"
  g["per-view merge (FacetCounter::merge, ::finish, sort_values, keyword_bytes)"] = "FacetCounter::merge|FacetCounter::finish|sort_values|keyword_bytes"
  for (k in g) { n = split(g[k], a, "|"); for (i = 1; i <= n; i++) member[a[i]] = member[a[i]] SUBSEP k }
}
/^[ \t]*[0-9]+[ \t]*$/ { flush(); per = $1 + 0; have = 1; next }
/^[ \t]+[0-9a-f]+ / { f = fname($0); if (f in member) { c = split(member[f], gs, SUBSEP); for (i = 2; i <= c; i++) hit[gs[i]] = 1 } if (index($0, "roaring::")) hit["roaring:: (any frame)"] = 1; next }
function flush(   k) { if (!have) return; total += per; for (k in hit) inc[k] += per; delete hit; have = 0 }
END { flush(); printf "total %d\n", total; for (k in inc) printf "%7.2f%%  %s\n", 100*inc[k]/total, k | "sort -rn"; close("sort -rn") }' "$1"
