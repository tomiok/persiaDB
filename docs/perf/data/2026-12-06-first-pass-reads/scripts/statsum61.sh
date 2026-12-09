#!/bin/sh
# 15.2.56, cycles by line: the tables of a stat61.sh or statx61.sh run, from its .tsv (round, place, kind or tag,
# side, group, event, count). One method: a side's figure is the mean of its runs; a difference is the head's mean
# over old's, in per cent. Nothing is run. The second side is `head`, or the name in the environment's SIDE2
# (`main` in the fourth session).
#   statsum61.sh events <runs.tsv>   per kind (or tag), group and event: runs a side, old's mean, the head's mean,
#                                    head over old in per cent, the lowest and highest run of each side
#   statsum61.sh rounds <runs.tsv>   per kind (or tag), the cycles of group m by round: old's mean of the round's
#                                    runs, the head's, head over old in per cent; then the rounds with the head
#                                    above old, out of the rounds
#   statsum61.sh kinds <runs.tsv>    (stat61.sh, or statx61.sh's fourth session) one line per kind or tag:
#                                    cycles old, head (group m), head over old in per cent, rounds with the head
#                                    above old, rounds; instructions and branch misses, head over old in per cent;
#                                    the decoder's µops old, head; the op cache's old, head; the decoder's share
#                                    of the two, old, head, in per cent (group f)
#   statsum61.sh layouts <runs.tsv>  (statx61.sh) per tag and side, one line: the runs, the mean cycles of group m, the
#                                    instructions, the decoder's µops and the op cache's (group f), the decoder's
#                                    share of the two, in per cent; then, over all the lines, the correlation of
#                                    cycles with the decoder's µops and the line fitted through them
set -u
M=${1:?events, rounds, kinds or layouts}; F=${2:?runs.tsv}; [ -s "$F" ] || { echo "STOP: no $F" >&2; exit 1; }
case $M in
events) awk -F'\t' -v H=${SIDE2:-head} '{ k = $3 "\t" $5 "\t" $6; if (!(k in seen)) { seen[k] = 1; order[++n] = k } s[k, $4] += $7; c[k, $4]++
      if (!((k, $4) in lo) || $7 < lo[k, $4]) lo[k, $4] = $7; if (!((k, $4) in hi) || $7 > hi[k, $4]) hi[k, $4] = $7 }
    END { for (i = 1; i <= n; i++) { k = order[i]; o = s[k, "old"] / c[k, "old"]; h = s[k, H] / c[k, H]
      printf "%s\t%d\t%d\t%.0f\t%.0f\t%+.2f\t%.0f\t%.0f\t%.0f\t%.0f\n", k, c[k, "old"], c[k, H], o, h, (h / o - 1) * 100, lo[k, "old"], hi[k, "old"], lo[k, H], hi[k, H] } }' "$F";;
rounds) awk -F'\t' -v H=${SIDE2:-head} '$5 == "m" && $6 == "cycles" { k = $3; if (!(k in seen)) { seen[k] = 1; order[++n] = k } s[k, $1, $4] += $7; c[k, $1, $4]++; if ($1 > R) R = $1 }
    END { for (i = 1; i <= n; i++) { k = order[i]; up = 0; t = 0
      for (r = 1; r <= R; r++) { if (!c[k, r, "old"] || !c[k, r, H]) continue; o = s[k, r, "old"] / c[k, r, "old"]; h = s[k, r, H] / c[k, r, H]; t++; if (h > o) up++
        printf "%s\t%d\t%.0f\t%.0f\t%+.2f\n", k, r, o, h, (h / o - 1) * 100 }
      printf "%s\t%s above old in %d of %d rounds\n", k, H, up, t } }' "$F";;
layouts) awk -F'\t' -v H=${SIDE2:-head} '{ k = $3 "\t" $4; if (!(k in seen)) { seen[k] = 1; order[++n] = k } e = $5 "/" $6; s[k, e] += $7; c[k, e]++ }
    END { for (i = 1; i <= n; i++) { k = order[i]; cy = s[k, "m/cycles"] / c[k, "m/cycles"]; ins = s[k, "m/instructions"] / c[k, "m/instructions"]
        d = s[k, "f/de_dis_uops_from_decoder.decoder_dispatched"] / c[k, "f/de_dis_uops_from_decoder.decoder_dispatched"]; oc = s[k, "f/de_dis_uops_from_decoder.opcache_dispatched"] / c[k, "f/de_dis_uops_from_decoder.opcache_dispatched"]
        printf "%s\t%d\t%.0f\t%.0f\t%.0f\t%.0f\t%.1f\n", k, c[k, "m/cycles"], cy, ins, d, oc, d / (d + oc) * 100
        sx += d; sy += cy; sxx += d * d; syy += cy * cy; sxy += d * cy }
      b = (n * sxy - sx * sy) / (n * sxx - sx * sx); a = (sy - b * sx) / n; r = (n * sxy - sx * sy) / sqrt((n * sxx - sx * sx) * (n * syy - sy * sy))
      printf "all\t%d binaries\tcorrelation of cycles with decoder uops r = %.3f\tcycles = %.0f + %.3f x decoder uops\n", n, r, a, b }' "$F";;
kinds) awk -F'\t' -v H=${SIDE2:-head} '{ k = $3; if (!(k in seen)) { seen[k] = 1; order[++n] = k } e = $5 "/" $6; s[k, $4, e] += $7; c[k, $4, e]++
      if (e == "m/cycles") { rs[k, $1, $4] += $7; rc[k, $1, $4]++; if ($1 > R) R = $1 } }
    function f(k, side, e) { return s[k, side, e] / c[k, side, e] }
    END { for (i = 1; i <= n; i++) { k = order[i]; up = 0; t = 0
      for (r = 1; r <= R; r++) if (rc[k, r, "old"] && rc[k, r, H]) { t++; if (rs[k, r, H] / rc[k, r, H] > rs[k, r, "old"] / rc[k, r, "old"]) up++ }
      d = "f/de_dis_uops_from_decoder.decoder_dispatched"; o = "f/de_dis_uops_from_decoder.opcache_dispatched"
      printf "%s\t%.0f\t%.0f\t%+.2f\t%d\t%d\t%+.2f\t%+.2f\t%.0f\t%.0f\t%.0f\t%.0f\t%.1f\t%.1f\n", k, f(k, "old", "m/cycles"), f(k, H, "m/cycles"), (f(k, H, "m/cycles") / f(k, "old", "m/cycles") - 1) * 100, up, t,
        (f(k, H, "m/instructions") / f(k, "old", "m/instructions") - 1) * 100, (f(k, H, "m/branch-misses") / f(k, "old", "m/branch-misses") - 1) * 100,
        f(k, "old", d), f(k, H, d), f(k, "old", o), f(k, H, o), f(k, "old", d) / (f(k, "old", d) + f(k, "old", o)) * 100, f(k, H, d) / (f(k, H, d) + f(k, H, o)) * 100 } }' "$F";;
*) echo "STOP: events, rounds, kinds or layouts" >&2; exit 1;;
esac
