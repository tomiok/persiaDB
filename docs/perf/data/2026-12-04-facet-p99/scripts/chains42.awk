# t42 helper: weights of the 3 frames just below an anchor frame (bare names), for samples holding the anchor
# (ANCHOR = a regex on the full frame text). Input: perf script -F period,ip,sym.
function bare(s,   t) { sub(/^[ \t]+[0-9a-f]+ /, "", s); sub(/ \(inlined\)$/, "", s); t = s
  if (t ~ /^</) { sub(/^.*>::/, "", t) }
  sub(/<.*$/, "", t); sub(/^.*::/, "", t); return t }
/^[ \t]*[0-9]+[ \t]*$/ { flush(); per = $1 + 0; have = 1; nf = 0; next }
/^[ \t]+[0-9a-f]+ / { nf++; full[nf] = $0; b[nf] = bare($0); next }
function flush(  i, a, k) { if (!have) return; total += per; a = 0
  for (i = 1; i <= nf; i++) if (full[i] ~ ANCHOR) { a = i; break }
  if (a) { k = (a > 1 ? b[a-1] : "-") " < " (a > 2 ? b[a-2] : "-") " < " (a > 3 ? b[a-3] : "-") " ... leaf " b[1]; w[k] += per; tot_a += per }
  have = 0 }
END { flush(); printf "total %d anchor %.2f%%\n", total, 100*tot_a/total
  for (k in w) if (100*w[k]/total >= 0.4) printf "%6.2f%% %s\n", 100*w[k]/total, k | "sort -rn"; close("sort -rn") }
