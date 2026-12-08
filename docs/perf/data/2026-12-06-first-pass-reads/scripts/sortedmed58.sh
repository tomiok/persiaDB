#!/bin/sh
# 15.2.56: one line per mode of a sorted49.sh label: each side's p50 as the median of its 40 runs, the median over
# the 20 rounds of the round's difference in percent (the mean of the head's two runs of the round against the mean
# of the base's two), and in how many rounds the head was slower. Usage: sortedmed58.sh <label> <base name> <head name>
T=/tmp/persia-wave8/t49; L=${1:?label}; A=${2:?base}; H=${3:?head}
med() { sort -n | awk '{v[NR]=$1} END {if (NR % 2) print v[(NR+1)/2]; else print (v[NR/2] + v[NR/2+1]) / 2}'; }
for mode in rw ro; do
  d=$(awk -F'\t' -v m=$mode -v A=$A -v H=$H '$4 == m { if ($3 == A) { b[$1] += $5; nb[$1]++ } else if ($3 == H) { h[$1] += $5; nh[$1]++ } }
    END { for (k in b) printf "%.4f\n", 100 * (h[k]/nh[k] - b[k]/nb[k]) / (b[k]/nb[k]) }' $T/runs/$L.tsv)
  printf '%s\t%s\t%s\t%s\t%d rounds\t%.5f\t%.5f\t%+.2f %%\t%d slower\n' $L $A $H $mode "$(echo "$d" | wc -l)" \
    "$(awk -F'\t' -v m=$mode -v s=$A '$4 == m && $3 == s {print $5}' $T/runs/$L.tsv | med)" \
    "$(awk -F'\t' -v m=$mode -v s=$H '$4 == m && $3 == s {print $5}' $T/runs/$L.tsv | med)" \
    "$(echo "$d" | med)" "$(echo "$d" | awk '$1 > 0' | wc -l)"
done
