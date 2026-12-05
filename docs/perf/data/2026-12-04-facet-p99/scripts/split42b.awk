# t42 (15.2.42): splits a frame-pointer record's cycles (perf script -F period,ip,sym) into exclusive parts, each sample
# counted once. Frames are taken by their bare names (path and generics stripped; perf names an inlined frame without
# its type) and placed by the anchors above them:
#   A = the facet counting: `FacetCounter::add` (the base; the fallback path) or `FacetWalk::count_run` / `count_ords` (after
#       15.2.42): `add<persia_engine::search::interrupt::Interruptible<..>>`, or the
#       bare view's in the fallback path); C = `collect_where` (the match walk); V = `Search::view`.
# Under A, the first rule that holds over the frames below A, in this order:
#   keyword column open  - keywords, keywords_stepped, keyword_column, into_ords
#   decode (whole block) - unpack, decode_into, decode (ForBuf::decode, ForBlock::decode_into / unpack, its memset)
#   block cache + lock   - get_item, touch, lock_contended, cached_item, get_cached
#   block hold + header  - hold_block, hold, check_block, block_range_held, read_held, u64_held, read_for_block
#   per-doc steps        - step, credit (the interrupt's per-document step through `Watched`)
#   match set: iteration - the frame just below A is `next` (the bitmap's iterator)
#   starts+ords read and checked (ords_into) - ords, ords_into, get_range, get_range_slow, get_slow, get, read_one, alone
#   count: add's own     - none of the above (the per-ord increment, the map, the values' merge)
# Under C (not under A): match set: build - the frame below C is the `keep` closure and a frame under it is push,
#   flush or append (Ascending::push, RoaringBitmap::append); otherwise matching and scoring.
# Under V alone: match set: build if a frame is flush or append (Ascending::finish), else view: other.
# Anything else: rest (open, thread pool, merge, page).
function bare(s,   t) { sub(/^[ \t]+[0-9a-f]+ /, "", s); sub(/ \(inlined\)$/, "", s); t = s
  if (t ~ /^</) { sub(/^.*>::/, "", t) }
  sub(/<.*$/, "", t); sub(/^.*::/, "", t); return t }
function anyb(lo, hi, re,   i) { for (i = lo; i <= hi; i++) if (b[i] ~ re) return 1; return 0 }
/^[ \t]*[0-9]+[ \t]*$/ { flush(); per = $1 + 0; have = 1; nf = 0; next }
/^[ \t]+[0-9a-f]+ / { nf++; full[nf] = $0; b[nf] = bare($0); next }
function flush(  i, a, c, v, k) { if (!have) return; total += per; a = 0; c = 0; v = 0
  for (i = 1; i <= nf; i++) {
    if (!a && (full[i] ~ / add<persia_engine::(search::interrupt::Interruptible|view::SegmentView|memtable::)/ || b[i] == "count_run" || b[i] == "count_ords")) a = i
    if (!c && b[i] == "collect_where") c = i
    if (!v && b[i] == "view" && full[i] ~ /view<persia_engine::/) v = i
  }
  if (a) {
    if (anyb(1, a-1, "^(keywords|keywords_stepped|keyword_column|into_ords)$")) k = "A keyword column open"
    else if (anyb(1, a-1, "^(unpack|decode_into|decode)$")) k = "A decode (whole block)"
    else if (anyb(1, a-1, "^(get_item|touch|lock_contended|cached_item|get_cached)$")) k = "A block cache + lock"
    else if (anyb(1, a-1, "^(hold_block|hold|check_block|block_range_held|read_held|u64_held|read_for_block)$")) k = "A block hold + header check"
    else if (anyb(1, a-1, "^(step|credit)$")) k = "A per-doc interrupt step"
    else if (a > 1 && b[a-1] == "next") k = "A match set: bitmap iteration"
    else if (anyb(1, a-1, "^(ords|ords_into|get_range|get_range_slow|get_slow|get|read_one|alone|held_block)$")) k = "A starts+ords read and checked (ords_into)"
    else k = "A count: FacetCounter::add's own"
  } else if (c) {
    if (c > 1 && b[c-1] ~ /^\{closure#/ && anyb(1, c-2, "^(push|flush|append)$")) k = "C match set: build (Ascending + RoaringBitmap::append at the base; the run buffer after)"
    else k = "C matching and scoring"
  } else if (v) {
    if (anyb(1, v-1, "^(flush|append)$")) k = "V match set: build (Ascending::finish)"
    else k = "V view: other"
  } else k = "rest (open, pool, merge, page)"
  w[k] += per; have = 0 }
END { flush(); printf "total %d\n", total; for (k in w) printf "%6.2f%%  %s\n", 100*w[k]/total, k | "sort -k2"; close("sort -k2") }
