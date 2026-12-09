#!/bin/sh
# 15.2.56, cycles by line: the relinks of shuf61.sh, the same object code at other addresses, from statx61.sh's
# runs (s61x: s0, s1 to s12 and the as-built pair, four runs a binary; s61y: s13 to s48, two runs a binary).
# A binary's figure is the mean of its runs; a side's figure is the mean of its relinks' figures (s1 to s<n>; s0,
# the unshuffled pair, and the as-built pair are printed and left out of it). Nothing is run.
#   layouts61.sh table <runs.tsv>...     per tag and side: runs, cycles, instructions, the decoder's µops, the op
#                                        cache's, the decoder's share of the two in per cent, the instruction
#                                        cache's fetch stalls (ic_fetch_stall.ic_stall_any, group f)
#   layouts61.sh summary <runs.tsv>...   per side over the relinks: their number, the mean of their cycles, the
#                                        standard deviation (n - 1), the lowest, the median, the highest; the
#                                        same for the decoder's share; then the head's mean over old's in per
#                                        cent with the standard error of that difference (the two sides taken as
#                                        independent samples), in how many seeds the head's relink takes more
#                                        cycles than old's of the same seed (the seeds pair nothing: each side's
#                                        sections differ, so one seed gives two unrelated orders), and the
#                                        correlation of cycles with the decoder's µops over all the relinks with
#                                        the line fitted through them, and R² of the least-squares plane through
#                                        the decoder's µops and the instruction cache's fetch stalls; then the
#                                        same summary over s1 to s12 alone, and over the relinks after s12 alone
# The second side is `head`, or the name in the environment's SIDE2 (the third session's `main`); the first is `old`,
# or the name in SIDE1.
# Usage: layouts61.sh table|summary <runs.tsv> [<runs.tsv>...]
# Corrected after its runs, from the review of #173 (2026-12-08): a mode other than table or summary, and in summary
# a side with no rows, stop non-zero; SIDE1 is new. The committed layouts-* outputs are unchanged (byte for byte).
# Corrected again, from the second review of #173 (2026-12-09): a summary with no relinks s1 to s99 of the first
# side, or fewer than two of a side in a range it summarises, and a binary with no rows of an event a figure
# divides by, stop non-zero (it printed -nan, exit 0). The committed layouts-* outputs are unchanged (byte for
# byte).
set -u
M=${1:?table or summary}; shift; [ $# -ge 1 ] || { echo "STOP: no runs file" >&2; exit 1; }
case $M in table|summary) ;; *) echo "STOP: table or summary, not '$M'" >&2; exit 1;; esac
for f in "$@"; do [ -s "$f" ] || { echo "STOP: no $f" >&2; exit 1; }; done
S1=${SIDE1:-old}; S2=${SIDE2:-head}; [ "$S1" != "$S2" ] || { echo "STOP: SIDE1 and SIDE2 are both $S1" >&2; exit 1; }
if [ $M = summary ]; then for s in "$S1" "$S2"; do
  cat "$@" | awk -F'\t' -v s="$s" '$4 == s { f = 1 } END { exit !f }' || { echo "STOP: no rows of side $s" >&2; exit 1; }
done; fi
cat "$@" | awk -F'\t' -v M=$M -v O="$S1" -v H="$S2" '
  { k = $3 "\t" $4; if (!(k in seen)) { seen[k] = 1; order[++n] = k } e = $5 "/" $6; s[k, e] += $7; c[k, e]++ }
  function fig(k, e) { return s[k, e] / c[k, e] }
  function stats(side, first, last,    i, j, m, v, t, x, nn, sd, med, a) {
    nn = 0; for (i = first; i <= last; i++) { k = "s" i "\t" side; if (!(k in seen)) continue; x[++nn] = cy[k]; m += cy[k] }
    m /= nn; for (i = 1; i <= nn; i++) v += (x[i] - m) ^ 2; sd = sqrt(v / (nn - 1))
    for (i = 1; i <= nn; i++) for (j = i + 1; j <= nn; j++) if (x[j] < x[i]) { t = x[i]; x[i] = x[j]; x[j] = t }
    med = (nn % 2) ? x[(nn + 1) / 2] : (x[nn / 2] + x[nn / 2 + 1]) / 2
    N[side] = nn; MEAN[side] = m; SD[side] = sd
    printf "%s\t%d relinks\tcycles: mean %.0f\tsd %.0f (%.2f %%)\tlowest %.0f\tmedian %.0f\thighest %.0f\n", side, nn, m, sd, sd / m * 100, x[1], med, x[nn]
    m = 0; v = 0; nn = 0; for (i = first; i <= last; i++) { k = "s" i "\t" side; if (!(k in seen)) continue; a[++nn] = sh[k]; m += sh[k] }
    m /= nn; for (i = 1; i <= nn; i++) v += (a[i] - m) ^ 2
    for (i = 1; i <= nn; i++) for (j = i + 1; j <= nn; j++) if (a[j] < a[i]) { t = a[i]; a[i] = a[j]; a[j] = t }
    printf "%s\t%d relinks\tdecoder share, %%: mean %.1f\tsd %.1f\tlowest %.1f\tmedian %.1f\thighest %.1f\n", side, nn, m, sqrt(v / (nn - 1)), a[1], (nn % 2) ? a[(nn + 1) / 2] : (a[nn / 2] + a[nn / 2 + 1]) / 2, a[nn]
  }
  function summary(first, last,    i, j, k, up, t, sx, sy, sxx, syy, sxy, nn, b, a, r, se, side, sz, szz, sxz, syz, mx, my, mz, cxx, czz, cxz, cxy, czy, b1, b2, det) {
    printf "relinks s%d to s%d\n", first, last
    stats(O, first, last); stats(H, first, last)
    se = sqrt(SD[O] ^ 2 / N[O] + SD[H] ^ 2 / N[H])
    printf "%s over %s\t%+.2f %%\tstandard error of the difference %.2f %% of %s\n", H, O, (MEAN[H] / MEAN[O] - 1) * 100, se / MEAN[O] * 100, O
    for (i = first; i <= last; i++) { if (!(("s" i "\t" O) in seen) || !(("s" i "\t" H) in seen)) continue; t++; if (cy["s" i "\t" H] > cy["s" i "\t" O]) up++ }
    printf "seeds with %s above %s\t%d of %d\n", H, O, up, t
    for (i = first; i <= last; i++) for (j = 1; j <= 2; j++) { side = (j == 1) ? O : H; k = "s" i "\t" side; if (!(k in seen)) continue
      nn++; sx += de[k]; sy += cy[k]; sz += ic[k]; sxx += de[k] ^ 2; syy += cy[k] ^ 2; szz += ic[k] ^ 2; sxy += de[k] * cy[k]; sxz += de[k] * ic[k]; syz += cy[k] * ic[k] }
    b = (nn * sxy - sx * sy) / (nn * sxx - sx * sx); a = (sy - b * sx) / nn; r = (nn * sxy - sx * sy) / sqrt((nn * sxx - sx * sx) * (nn * syy - sy * sy))
    printf "cycles against decoder uops\t%d binaries\tr = %.3f\tr2 = %.3f\tcycles = %.0f + %.4f x decoder uops\n", nn, r, r * r, a, b
    mx = sx / nn; my = sy / nn; mz = sz / nn; cxx = sxx - nn * mx * mx; czz = szz - nn * mz * mz; cxz = sxz - nn * mx * mz; cxy = sxy - nn * mx * my; czy = syz - nn * mz * my
    det = cxx * czz - cxz * cxz; b1 = (cxy * czz - czy * cxz) / det; b2 = (czy * cxx - cxy * cxz) / det
    printf "cycles against decoder uops and fetch stalls\t%d binaries\tR2 = %.3f\tcycles = %.0f + %.4f x decoder uops + %.4f x fetch stalls\n", nn, (b1 * cxy + b2 * czy) / (syy - nn * my * my), my - b1 * mx - b2 * mz, b1, b2
  }
  function enough(first, last,    i, j, side, nn) { for (j = 1; j <= 2; j++) { side = (j == 1) ? O : H; nn = 0
      for (i = first; i <= last; i++) if (("s" i "\t" side) in seen) nn++
      if (nn < 2) { printf "STOP: %d relinks of %s in s%d to s%d, fewer than two\n", nn, side, first, last > "/dev/stderr"; exit 1 } } }
  END {
    split("m/cycles m/instructions f/de_dis_uops_from_decoder.decoder_dispatched f/de_dis_uops_from_decoder.opcache_dispatched f/ic_fetch_stall.ic_stall_any", need, " ")
    for (i = 1; i <= n; i++) for (j = 1; j <= 5; j++) if (!c[order[i], need[j]]) { k = order[i]; gsub(/\t/, " ", k); printf "STOP: %s has no rows of %s\n", k, need[j] > "/dev/stderr"; exit 1 }
    for (i = 1; i <= n; i++) { k = order[i]; cy[k] = fig(k, "m/cycles"); de[k] = fig(k, "f/de_dis_uops_from_decoder.decoder_dispatched"); oc[k] = fig(k, "f/de_dis_uops_from_decoder.opcache_dispatched"); sh[k] = de[k] / (de[k] + oc[k]) * 100; ic[k] = fig(k, "f/ic_fetch_stall.ic_stall_any")
      if (M == "table") printf "%s\t%d\t%.0f\t%.0f\t%.0f\t%.0f\t%.1f\t%.0f\n", k, c[k, "m/cycles"], cy[k], fig(k, "m/instructions"), de[k], oc[k], sh[k], ic[k] }
    if (M == "summary") { last = 0; for (i = 1; i <= 99; i++) if (("s" i "\t" O) in seen) last = i
      if (!last) { printf "STOP: no relinks s1 to s99 of %s\n", O > "/dev/stderr"; exit 1 }
      enough(1, last); if (last > 12) { enough(1, 12); enough(13, last) }
      summary(1, last); if (last > 12) { summary(1, 12); summary(13, last) } }
  }'
