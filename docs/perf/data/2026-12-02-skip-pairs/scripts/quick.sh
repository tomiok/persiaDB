#!/bin/sh
# Quick alternating check of one variant binary against base on the walk rows: base, variant, base, variant.
set -u
T=/tmp/persia-wave8/t33; V=$1; O=$T/out/quick-$V; mkdir -p $O
F=${F:-search_single_term_split/w3/next$|search_top10/and$|search_top10/phrase$}
for i in 1 2; do for b in base $V; do
  CRITERION_HOME=$O/crit-$b $T/bin/search-$b --bench --warm-up-time 2 --measurement-time 4 "$F" > $O/$b-r$i.log 2>&1
done; done
for f in base-r1 $V-r1 base-r2 $V-r2; do awk -v f=$f '/^search_/ {name=$1} /time:/ {t=$0; sub(/.*time: *\[/,"",t); split(t,a," "); print name" "f" "a[3]a[4]}' $O/$f.log; done > $O/long.txt
for n in $(awk '{print $1}' $O/long.txt | sort -u); do printf "%-40s" $n; for f in base-r1 $V-r1 base-r2 $V-r2; do printf " %-10s" "$(awk -v n=$n -v f=$f '$1==n && $2==f {print $3}' $O/long.txt)"; done; echo; done
