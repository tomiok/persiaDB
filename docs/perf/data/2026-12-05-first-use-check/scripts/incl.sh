#!/bin/sh
# 15.2.44: inclusive and self shares by function name of a frame-pointer call-graph record (perf script with inlined
# frames kept; each function counted once per sample). Usage: incl.sh <record.data> [comm]
perf script -i $1 ${2:+--comm $2} -F comm,ip,sym 2>/dev/null | awk '
function name(s) { sub(/^[ \t]+[0-9a-f]+ /, "", s); sub(/ \(inlined\)$/, "", s); sub(/\+0x[0-9a-f]+$/, "", s); return s }
function flush(   i, seen) {
  if (n == 0) return
  total++; self[fr[1]]++
  delete seen
  for (i = 1; i <= n; i++) if (!seen[fr[i]]) { seen[fr[i]] = 1; inc[fr[i]]++ }
  n = 0
}
/^[^ \t]/ { flush(); next }
/^[ \t]+[0-9a-f]+ / { fr[++n] = name($0); next }
END {
  flush()
  printf "samples %d\n--- inclusive\n", total
  for (k in inc) if (inc[k]/total >= 0.003) printf "%7.2f%%  %s\n", 100*inc[k]/total, k | "sort -rn | head -70"
  close("sort -rn | head -70")
  print "--- self"
  for (k in self) if (self[k]/total >= 0.003) printf "%7.2f%%  %s\n", 100*self[k]/total, k | "sort -rn | head -40"
  close("sort -rn | head -40")
}'
