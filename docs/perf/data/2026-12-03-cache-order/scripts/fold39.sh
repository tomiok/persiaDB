#!/bin/sh
# 15.2.39: folds a frame-pointer call-graph record into period-weighted inclusive cycles of the block cache's
# functions (each sample's period counted once per function on its stack, inlined frames included).
# Usage: fold39.sh <record.data>  ->  total cycles, and per function: cycles, share
perf script -i $1 -F period,ip,sym 2>/dev/null | awk '
function name(s) { sub(/^[ \t]+[0-9a-f]+ /, "", s); sub(/ \(inlined\)$/, "", s); sub(/<.*$/, "", s); return s }
function flush(   i, k, seen) {
  if (!have) return
  total += per; delete seen
  for (i = 1; i <= n; i++) if ((fr[i] in want) && !seen[fr[i]]) { seen[fr[i]] = 1; inc[fr[i]] += per }
  n = 0; have = 0
}
BEGIN { split("compact retain touch insert get_item lock_contended evict_segment", w, " "); for (i in w) want[w[i]] = 1 }
/^[ \t]*[0-9]+[ \t]*$/ { flush(); per = $1 + 0; have = 1; next }
/^[ \t]+[0-9a-f]+ / { fr[++n] = name($0); next }
END { flush(); printf "total %d\n", total; for (k in want) printf "%s %d %.4f\n", k, inc[k], (total ? inc[k]/total : 0) }'
