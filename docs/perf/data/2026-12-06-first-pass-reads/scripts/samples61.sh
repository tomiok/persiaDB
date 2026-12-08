#!/bin/sh
# 15.2.56, cycles by line: a perf record's samples as period<TAB>mangled symbol<TAB>offset in the symbol (hex).
# A sample outside any symbol keeps perf's "[unknown]" and offset 0. Stops with a non-zero status when perf script
# does or prints nothing (a check added after the tables were first made, from the batch's review; the tables made
# again with it are the same, byte for byte).
# Usage: samples61.sh <record.data> > x.samples
set -u
t=$(mktemp) || exit 1; trap 'rm -f "$t"' EXIT
perf script --no-demangle -i "${1:?record}" -F period,ip,sym,symoff > "$t" 2>/dev/null || { echo "STOP: perf script $1" >&2; exit 1; }
[ -s "$t" ] || { echo "STOP: perf script $1 printed nothing" >&2; exit 1; }
awk '{ p = $1; s = $3; o = "0"; n = index(s, "+0x"); if (n) { o = substr(s, n + 3); s = substr(s, 1, n - 1) } print p "\t" s "\t" o }' "$t"
