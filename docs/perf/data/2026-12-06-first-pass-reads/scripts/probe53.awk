# 15.2.53 step 1: the page-cache probes (runs with P53_PROBE) by row: for each block read and each hint, the pages of
# its range (n), how many were resident before (in), the resident pages right before its first page (before, up to
# 32) and right after its last (after). The kernel reads ahead on a pread miss (mm/readahead.c page_cache_sync_ra)
# when the pages present right before it outnumber the read's pages ("context": a window of min(before + n, 32) pages
# from the read's first page), or when the read starts where this file's previous read ended ("sequential"); a hint
# (POSIX_FADV_WILLNEED) reads its pages and nothing else. Input: flat53.sh's TSV of probe runs.
# Output TSV: side iter row tag n_records miss ctx fired win_pages full_before beyond_pages
#   miss         records whose range was not all resident before (block reads: a read that waited for the disk,
#                or for a hint still in flight; hints: a hint that had pages to read)
#   ctx          of those, the ones whose resident pages right before outnumber the range's pages (the kernel's
#                context condition: a miss there reads ahead)
#   fired        block reads after which more pages right after the block were resident than before (readahead
#                that came with the read; at main a hint finishing during the read can count here too)
#   win_pages    those reads' added pages after the block, summed
#   full_before  records whose range was all resident before (block reads: no disk; hints: nothing to read)
#   beyond_pages for the hints with ctx: the pages the kernel's window would have read past the hinted range had the
#                read been left to it, min(before + n, 32) - n, summed
BEGIN { FS = OFS = "\t" }
($5 == "block" || $5 == "hint") && $16 == 1 {
  g = $2 SUBSEP $1 SUBSEP $4 SUBSEP $5; if (!(g in seen)) { seen[g] = 1; order[++ng] = g }
  n = $17; inside = $18; before = $19; after = $20; pafter = $24
  r[g]++
  if (inside < n) { miss[g]++; if (before > n) { ctx[g]++; w = before + n; if (w > 32) w = 32; beyond[g] += w - n } }
  else full[g]++
  if ($5 == "block" && pafter > after) { fired[g]++; win[g] += pafter - after }
}
END { for (i = 1; i <= ng; i++) { g = order[i]; split(g, p, SUBSEP)
  print p[1], p[2], p[3], p[4], r[g] + 0, miss[g] + 0, ctx[g] + 0, fired[g] + 0, win[g] + 0, full[g] + 0, beyond[g] + 0 } }
