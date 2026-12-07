# 15.2.49: from flat49.sh's TSV, per row: blocks read, queries that read any, the runs of consecutive blocks of one
# section within a query in read order (what coalescing a multi-block read would turn into one request), and how many
# blocks an earlier read of the pass would have brought in had each miss read its whole aligned group of G blocks
# (G = 2, 4, 8, 16, 32: 32 KiB to 512 KiB), counted over the whole pass in order.
BEGIN { FS = "\t"; ng = split("2 4 8 16 32", G, " ") }
{
  row = $2; key = $7 "/" $4 "/" $5; blocks[row]++
  if ($1 != lastq) { nq[row]++; lastq = $1; lastkey = ""; }
  if (!(key == lastkey && $6 == lastidx + 1)) runs[row]++
  lastkey = key; lastidx = $6
  for (i = 1; i <= ng; i++) { g = key "/" G[i] "/" int($6 / G[i]); if (g in seen) cov[row, i]++; else { seen[g] = 1; req[row, i]++ } }
  if (!(row in order)) { order[row] = ++n; name[n] = row }
}
END {
  printf "row\tqueries_reading\tblocks\truns\tblocks_per_query"; for (i = 1; i <= ng; i++) printf "\treqs_G%d", G[i]; printf "\n"
  for (j = 1; j <= n; j++) { r = name[j]; printf "%s\t%d\t%d\t%d\t%.1f", r, nq[r], blocks[r], runs[r], blocks[r] / nq[r]; for (i = 1; i <= ng; i++) printf "\t%d", req[r, i]; printf "\n" }
}
