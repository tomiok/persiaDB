#!/bin/sh
# t40 A/B (15.2.40's regressions against the morning base): the base bench binaries (t40-bbench worktree, target-bench-base)
# against the head's (ea15c42, target-bench-h40), alternating base, head, base, head, each in criterion-ab/<bench>,
# --save-baseline ab-<side>-r<run>, on the rows that read +3 % or more.
set -u
T=/tmp/persia-wave8/t40; O=$T/out/ab; mkdir -p $O
quiet() { k=0; while [ $k -lt 30 ]; do l=$(cut -d' ' -f1 /proc/loadavg); [ "$(echo "$l < 1.0" | bc)" = 1 ] && return; sleep 10; k=$((k+1)); done; echo "load did not settle: $(cat /proc/loadavg)"; }
KW='^search_keyword_columns/(score_facet_sku|sort_sku|sort_sku_facet_sku)$'
SE='^(search_top10/phrase|search_relaxed/(facets/fill/plain|l2|l5/recency|l3/tiers|l0/compiled_synonyms|off|facets/deep)|search_suite/term|search_single_term_split/w3/next)$'
for run in 1 2; do for side in base h40; do
  for x in "keyword_columns:$KW" "search:$SE"; do n=${x%%:*}; f=${x#*:}
    quiet; $T/machine-state.sh "before ab $n $side r$run" > /dev/null
    cd $T && CRITERION_HOME=$T/criterion-ab/$n $T/bin/bench-$n-$side --bench --save-baseline ab-$side-r$run "$f" > $O/$n-$side-r$run.log 2>&1; s=$?
    $T/machine-state.sh "after ab $n $side r$run exit $s" > /dev/null; echo "ab $n $side r$run exit $s $(date -Is)"; [ $s = 0 ] || exit 1
  done
done; done
echo "ab done $(date -Is)"
