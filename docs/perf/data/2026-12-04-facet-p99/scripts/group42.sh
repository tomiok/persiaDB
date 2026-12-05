#!/bin/sh
# t42: the split42b.awk parts of each record grouped for the write-up, in cycles (G = 1e9, the record's total × the
# part's share): decode; read, check and count (starts+ords read and checked, the counter's own loop, the per-document
# step, the bitmap's iteration); match set built (collect_where's push and the view's finish); block cache + hold;
# matching and scoring; the rest (keyword open, view other, open, pool, merge, page). Usage: group42.sh <phase>...
cd /tmp/persia-wave8/t42/out/perf
echo "| record | total G | decode | read, check, count | match set built | cache + hold | matching, scoring | rest |"
echo "|---|---|---|---|---|---|---|---|"
for p in "$@"; do for q in f096 f068 f067 f151 f063; do for r in 1 2; do f=$p-$q-fp-r$r.splitb.txt
  awk -v n="$p-$q-fp-r$r" 'NR==1 {t=$2; next} {v=$1; sub(/%/,"",v); s=$0; sub(/^ *[0-9.]+%  /,"",s)
    if (s ~ /decode/) d+=v; else if (s ~ /starts\+ords|count:|per-doc|bitmap iteration/) c+=v; else if (s ~ /match set: build/) m+=v
    else if (s ~ /block cache|block hold/) h+=v; else if (s ~ /matching and scoring/) x+=v; else o+=v }
    END { g=t/1e9; printf "| %s | %.2f | %.2f (%.1f %%) | %.2f (%.1f %%) | %.2f (%.1f %%) | %.2f (%.1f %%) | %.2f (%.1f %%) | %.2f (%.1f %%) |\n", n, g, g*d/100, d, g*c/100, c, g*m/100, m, g*h/100, h, g*x/100, x, g*o/100, o }' $f
done; done; done
