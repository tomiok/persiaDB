# t42 helper: for samples with a frame named ANCHOR (bare) and none named EXCL (regex on bare names, optional), the
# weight of each leaf frame (bare name) and of the leaf's parent; % of all samples.
function bare(s,   t) { sub(/^[ \t]+[0-9a-f]+ /, "", s); sub(/ \(inlined\)$/, "", s); t = s
  if (t ~ /^</) { sub(/^.*>::/, "", t) }
  sub(/<.*$/, "", t); sub(/^.*::/, "", t); return t }
/^[ \t]*[0-9]+[ \t]*$/ { flush(); per = $1 + 0; have = 1; nf = 0; next }
/^[ \t]+[0-9a-f]+ / { nf++; b[nf] = bare($0); next }
function flush(  i, a, x) { if (!have) return; total += per; a = 0; x = 0
  for (i = 1; i <= nf; i++) { if (b[i] == ANCHOR) a = 1; if (EXCL != "" && b[i] ~ EXCL) x = 1 }
  if (a && !x) { w[b[1] " < " (nf > 1 ? b[2] : "-") " < " (nf > 2 ? b[3] : "-")] += per; tot += per }
  have = 0 }
END { flush(); printf "total %d selected %.2f%%\n", total, 100*tot/total
  for (k in w) if (100*w[k]/total >= 0.25) printf "%6.2f%% %s\n", 100*w[k]/total, k | "sort -rn"; close("sort -rn") }
