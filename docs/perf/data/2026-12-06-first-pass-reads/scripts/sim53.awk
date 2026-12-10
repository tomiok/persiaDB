# 15.2.53 step 1: candidate (a), simulated over main's read log: where a hint's block has the two blocks before it in
# its section read earlier in the process (proxy53.awk's R2, or A2 with -v P=A), the
# hint asks for W blocks from that block (W = 8, 128 KiB, the kernel's largest window here; not cut to the blocks the
# section has, which the log does not know) instead of its own. Counts, by row, main's block reads that waited (30 µs or
# more) and that such an earlier window covers (would have found their pages asked for ahead), and the windows' blocks
# (below). Not a measurement of the rule: the page cache and the
# timing would change with it. -v P=A: the two blocks before count when read, asked for by a hint, or inside an
# earlier window (what the engine has asked the kernel for); otherwise only when read.
# Input: sort53.sh's TSV of a read-log run of main; -v S=<side> -v W=8 [-v P=A].
# A window's blocks are counted once, by what the process had done with them when the window asked: "new" (neither
# read nor asked for: of them, "never read" are never read in the pass, an upper bound since windows are not cut at the
# section's end), "again" (already read, so in the page cache: asked for again), "asked" (already asked for by a hint).
# Output TSV: iter row reads slow slow_in_window windows window_blocks_new new_never_read window_blocks_again
#   window_blocks_asked
BEGIN { FS = OFS = "\t"; if (!W) W = 8 }
function known(k) { return (k in rd) || (P == "A" && ((k in hd) || (k in cov))) }
$2 != S { next }
{ sec = $10 "|" $6 "|" $7; it = $1 }
$5 == "hint" {
  # the hint's own blocks are asked for before a window it opens is counted (a window's block that this hint asks
  # for is "asked", not "new"); the condition looks only at blocks before i, which the loop below has marked already
  for (i = $8; i <= $9; i++) hd[it, sec "|" i] = 1
  for (i = $8; i <= $9; i++) {
    if (known(it SUBSEP sec "|" (i - 1)) && known(it SUBSEP sec "|" (i - 2))) {
      win[it, $4]++
      for (j = i + 1; j < i + W; j++) { k = it SUBSEP sec "|" j; if (!(k in cov)) { cov[k] = 1
        if (k in rd) again[it, $4]++; else if (k in hd) asked[it, $4]++; else { extra[it, $4]++; ex[k] = $4 } } }
    }
  }
}
$5 == "block" { k = it SUBSEP sec "|" $8; rd[k] = 1; g = it SUBSEP $4; if (!(g in seen)) { seen[g] = 1; o[++n] = g }
  reads[g]++; if ($13 >= 30000) { slow[g]++; if (k in cov) slowcov[g]++ } }
END { for (k in ex) if (!(k in rd)) never[substr(k, 1, index(k, SUBSEP) - 1), ex[k]]++
  for (i = 1; i <= n; i++) { g = o[i]; split(g, p, SUBSEP)
    print p[1], p[2], reads[g] + 0, slow[g] + 0, slowcov[g] + 0, win[g] + 0, extra[g] + 0, never[g] + 0, again[g] + 0, asked[g] + 0 } }
