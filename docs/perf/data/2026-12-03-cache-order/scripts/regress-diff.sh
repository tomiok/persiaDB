#!/bin/sh
# 15.2.39 fix-up (run inline in the session, this file holds the same command): the self shares of each regress/
# record side by side, base r1 r2 | head r1 r2 | head − base averaged, symbols normalized (generic arguments after `::<`
# dropped, the name cut at 110 characters, so a type's methods may share a line).
T=/tmp/persia-wave8/t39; O=$T/out/regress; cd $O
norm() { grep -E "^ +[0-9]" $1 | sed -E 's/^ +([0-9.]+)% +\[[^]]*\] +/\1\t/' | awk -F'\t' '{s=$2; gsub(/::<[^ ]*/,"",s); gsub(/ +$/,"",s); a[substr(s,1,110)]+=$1} END{for(k in a) printf "%s\t%.2f\n", k, a[k]}'; }
for rn in facets-fill l1; do
  for s in base head; do for r in 1 2; do norm $rn-$s-r$r.self.txt > $rn-$s-r$r.norm; done; done
  cat $rn-*-r*.norm | cut -f1 | sort -u | while read -r k; do v=""; for f in $rn-base-r1 $rn-base-r2 $rn-head-r1 $rn-head-r2; do x=$(awk -F'\t' -v k="$k" '$1==k{print $2}' $f.norm); v="$v ${x:-0}"; done; echo "$v | $k"; done \
    | awk '{d=($3+$4-$1-$2)/2; printf "%6.2f %6.2f | %6.2f %6.2f | %+6.2f  ", $1,$2,$3,$4,d; for(i=6;i<=NF;i++) printf "%s ", $i; print ""}' > $rn.diff.txt
done
