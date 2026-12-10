# 15.2.53 step 1: can the engine tell the kernel's context condition from what it knows? For each hint of main's probe
# runs that had pages to read (not all resident), the probe's condition (ctx: the resident pages right before the range
# outnumber its pages) against proxies the engine could keep: R, the block before the hinted range (same section)
# was read earlier in the process (what s6's rule looked at through the block cache); A, that block was read or
# asked for by a hint earlier in the process. Input: sort53.sh's TSV of probe runs; -v S=<main side> [-v W=8].
# R2: the two blocks before were both read earlier; A2: both read or asked for by a hint earlier.
# AW: candidate (a)'s whole condition as sim53.awk -v P=A applies it: the two blocks before read, asked for by a hint,
# or inside a window of W blocks that an earlier hint's block meeting the same condition opened (sim53.awk's rule,
# replayed here over the probe runs; tested at the range's first block like the others).
# Output TSV: iter row ctx R A R2 A2 AW hints
BEGIN { FS = OFS = "\t"; if (!W) W = 8 }
function kn(k) { return (k in rd) || (k in hd) || (k in cov) }
$2 != S { next }
{ sec = $10 "|" $6 "|" $7 }
$5 == "hint" && $16 == 1 && $18 < $17 {
  p = sec "|" ($8 - 1); p2 = sec "|" ($8 - 2); r = ((S, $1, p) in rd) ? 1 : 0; a = (r || ((S, $1, p) in hd)) ? 1 : 0
  r2 = (r && ((S, $1, p2) in rd)) ? 1 : 0
  a2 = (a && (((S, $1, p2) in rd) || ((S, $1, p2) in hd))) ? 1 : 0
  aw = (kn(S SUBSEP $1 SUBSEP p) && kn(S SUBSEP $1 SUBSEP p2)) ? 1 : 0
  n[$1, $4, ($19 > $17) ? 1 : 0, r, a, r2, a2, aw]++ }
$5 == "hint" {
  for (i = $8; i <= $9; i++) hd[S, $1, sec "|" i] = 1
  for (i = $8; i <= $9; i++)
    if (kn(S SUBSEP $1 SUBSEP sec "|" (i - 1)) && kn(S SUBSEP $1 SUBSEP sec "|" (i - 2)))
      for (j = i + 1; j < i + W; j++) cov[S, $1, sec "|" j] = 1 }
$5 == "block" { rd[S, $1, sec "|" $8] = 1 }
END { for (g in n) { split(g, q, SUBSEP); print q[1], q[2], q[3], q[4], q[5], q[6], q[7], q[8], n[g] } }
