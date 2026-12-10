# 15.2.53 step 1: at the base (probe runs), for the block reads of a set of queries that found their block resident
# (no disk), which earlier read of the process brought the pages, by the kernel's rule (mm/readahead.c
# page_cache_sync_ra) applied to every earlier miss in the log: a miss whose resident pages right before outnumber its
# n pages ("ctx") reads min(before + n, 32) pages from its first page; a miss that starts on the page where the log's
# previous read ended, or the next ("seq", the file's previous read: an approximation, the log does not know the
# file's own position) reads 16 pages (get_init_ra_size of 5 pages). The latest such window holding the block's first
# page is its origin; "none" when no modelled window holds it (the open's reads and hints, a marker's asynchronous
# readahead, or a window the probes undercount: mincore sees only finished pages, the kernel counts pages in flight).
# Input: sort53.sh's TSV of probe runs; -v S=<base side> -v FL=<file of seq numbers>.
# Output TSV: iter origin origin_row reads
BEGIN { FS = OFS = "\t"; while ((getline l < FL) > 0) fl[l] = 1 }
$2 != S || $5 != "block" { next }
{ it = $1; first = int(($10 + $11) / 4096); last = int(($10 + $11 + $12 - 1) / 4096) }
($3 in fl) && $18 == $17 {
  o = "none"; orow = "-"
  for (i = nw[it]; i >= 1; i--) if (wa[it, i] <= first && first <= wb[it, i]) { o = wk[it, i]; orow = wr[it, i]; break }
  n[it, o, orow]++ }
$18 < $17 { w = 0; k = ""
  if ($19 > $17) { w = $19 + $17; if (w > 32) w = 32; k = "ctx" }
  else if ((it in pl) && (first == pl[it] || first == pl[it] + 1)) { w = 16; k = "seq" }
  if (w) { nw[it]++; wa[it, nw[it]] = first; wb[it, nw[it]] = first + w - 1; wk[it, nw[it]] = k; wr[it, nw[it]] = $4 } }
{ pl[it] = last }
END { for (g in n) { split(g, p, SUBSEP); print p[1], p[2], p[3], n[g] } }
