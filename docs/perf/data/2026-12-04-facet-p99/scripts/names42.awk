# t42: per sample, bare frame names (generics and paths stripped); prints the self (leaf) and inclusive weights of
# bare names, to tune split42.awk. Input: perf script -F period,ip,sym.
function bare(s,   t) { sub(/^[ \t]+[0-9a-f]+ /, "", s); sub(/ \(inlined\)$/, "", s); t = s
  if (t ~ /^</) { sub(/^.*>::/, "", t) }  # <T as Trait>::method
  sub(/<.*$/, "", t); sub(/^.*::/, "", t); return t }
/^[ \t]*[0-9]+[ \t]*$/ { flush(); per = $1 + 0; have = 1; nf = 0; next }
/^[ \t]+[0-9a-f]+ / { nf++; f = bare($0); if (nf == 1) leaf = f; seen[f] = 1; next }
function flush(  k) { if (!have) return; total += per; self[leaf] += per; for (k in seen) inc[k] += per; delete seen; have = 0 }
END { flush(); printf "total %d\n", total; for (k in self) if (100*self[k]/total >= 0.3) printf "self %6.2f%% %s\n", 100*self[k]/total, k | "sort -k2 -rn"; close("sort -k2 -rn")
  for (k in inc) if (100*inc[k]/total >= 2) printf "incl %6.2f%% %s\n", 100*inc[k]/total, k | "sort -k2 -rn"; close("sort -k2 -rn") }
