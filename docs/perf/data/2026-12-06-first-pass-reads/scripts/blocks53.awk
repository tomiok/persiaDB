# 15.2.53 step 1: the read log by row and section, one run (side, iteration) at a time. Input: flat53.sh's TSV sorted
# by side, iter, seq, at_ns (sort53.sh). A block read is "fast" when its read took under 30 µs (its pages were in the
# page cache: read ahead by the kernel, or asked for by a hint whose read had finished); a block read is "hinted" when
# a hint of the same query asked for it before the read started. Hinted blocks are counted once per query.
# Output TSV: side iter row section blocks fast hinted hinted_fast hint_calls hinted_blocks hinted_read
BEGIN { FS = OFS = "\t" }
function flush(   k, p) {
  for (k in hb) { split(k, p, SUBSEP); hbn[p[1], p[2], p[3], p[4]]++; if ((p[5]) in rd) hrd[p[1], p[2], p[3], p[4]]++ }
  delete hb; delete rd
}
$5 == "hint" || $5 == "block" {
  run = $2 SUBSEP $1; q = run SUBSEP $3
  if (q != lastq) { flush(); lastq = q }
  row = $4; sec = $6; key = $10 "|" $6 "|" $7; g = run SUBSEP row SUBSEP sec
  if (!(g in seen)) { seen[g] = 1; order[++ng] = g }
  if ($5 == "hint") { calls[g]++; for (i = $8; i <= $9; i++) hb[run, row, sec, key "|" i] = 1 }
  else { b[g]++; k = key "|" $8; rd[k] = 1; f = ($13 < 30000); if (f) fa[g]++
    if ((run, row, sec, k) in hb) { h[g]++; if (f) hf[g]++ } }
}
END { flush()
  for (i = 1; i <= ng; i++) { g = order[i]; split(g, p, SUBSEP)
    print p[1], p[2], p[3], p[4], b[g] + 0, fa[g] + 0, h[g] + 0, hf[g] + 0, calls[g] + 0, hbn[g] + 0, hrd[g] + 0 } }
