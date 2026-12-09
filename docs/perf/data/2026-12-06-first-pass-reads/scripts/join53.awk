# 15.2.53 step 1: main's hints against the base's reads, query by query (the same plan in the same order on both
# sides; iteration k of one side paired with iteration k of the other). Input: sort53.sh's TSV of both sides; -v B=<base
# side> -v M=<main side>. For each block main hinted (once per query): did the base's same query read it, and in under
# 30 µs (already in the page cache: the kernel's readahead had brought it)? For each block the base read in under 30 µs:
# did main hint it, and was main's read fast?
# Output TSV: iter row section class count, classes:
#   hinted:base_fast  hinted:base_slow  hinted:base_unread    (main's hinted blocks by the base's read of them)
#   basefast:hinted_fast basefast:hinted_slow basefast:unhinted_fast basefast:unhinted_slow basefast:unread
#                                                             (the base's fast reads by main's hint and read of them)
#   baseslow:hinted_fast baseslow:hinted_slow baseslow:unhinted_fast baseslow:unhinted_slow baseslow:unread
BEGIN { FS = OFS = "\t" }
$5 != "hint" && $5 != "block" { next }
{ key = $1 SUBSEP $3 SUBSEP $10 "|" $6 "|" $7; row[$1, $3] = $4 }
$2 == B && $5 == "block" { k = key "|" $8; if (!(k in bs)) { bs[k] = ($13 < 30000) ? "fast" : "slow"; bsec[k] = $6 } }
$2 == M && $5 == "hint" { for (i = $8; i <= $9; i++) { k = key "|" i; if (!(k in mh)) { mh[k] = $15; msec[k] = $6 } } }
$2 == M && $5 == "block" { k = key "|" $8; if (!(k in mr)) { mr[k] = ($13 < 30000) ? "fast" : "slow"; mat[k] = $15; msec[k] = $6 } }
END {
  for (k in mh) { split(k, p, SUBSEP); c = (k in bs) ? "base_" bs[k] : "base_unread"; n[p[1], row[p[1], p[2]], msec[k], "hinted:" c]++ }
  for (k in bs) { split(k, p, SUBSEP)
    if (!(k in mr)) c = "unread"; else c = (((k in mh) && mh[k] <= mat[k]) ? "hinted_" : "unhinted_") mr[k]
    n[p[1], row[p[1], p[2]], bsec[k], "base" bs[k] ":" c]++ }
  for (g in n) { split(g, p, SUBSEP); print p[1], p[2], p[3], p[4], n[g] } }
