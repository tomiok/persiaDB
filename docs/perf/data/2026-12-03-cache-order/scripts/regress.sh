#!/bin/sh
# Fix-up: where `search_relaxed/facets/fill` and `l1` spend the head's extra time. perf record (cycles:u) of the base
# and head bench binaries, --profile-time 8, alternating base, head, base, head, each reported over its last 7.5 s.
T=/tmp/persia-wave8/t39; O=$T/out/regress; cd $T
for r in 1 2; do for row in "facets-fill:search_relaxed/facets/fill\$" "l1:search_relaxed/l1\$"; do for s in base head; do
  rn=${row%%:*}; f=${row#*:}; name=$rn-$s-r$r
  $T/machine-state.sh "before perf $name" >/dev/null
  CRITERION_HOME=$T/criterion-regress perf record -q -e cycles:u -F 4000 -o $O/$name.data -- $T/bin/search-$s --bench "$f" --profile-time 8 > $O/$name.log 2>&1; st=$?
  $T/machine-state.sh "after perf $name exit $st" >/dev/null
  e=$(perf script -i $O/$name.data -F time 2>/dev/null | tail -1 | tr -d ' :'); b=$(echo "$e - 7.5" | bc); echo "$b,$e" > $O/$name.window
  perf report -i $O/$name.data --time $b,$e --no-children --sort sym -g none --stdio --percent-limit 0.1 2>/dev/null | grep -v '^$' > $O/$name.self.txt
  echo "$name exit $st $(grep -m1 'Event count' $O/$name.self.txt) iters: $(grep -oE '[0-9]+ iterations' $O/$name.log | head -1)"
done; done; done
