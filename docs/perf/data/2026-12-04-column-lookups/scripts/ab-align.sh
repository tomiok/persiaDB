#!/bin/sh
# t40 context: the base (t40-bbench, 9702683 + the sparse bench) and head (t40-h40, ea15c42) bench binaries
# keyword_columns and search with every function 64-byte aligned, own target dirs; then the A/B of ab.sh on them,
# alternating base, head, base, head (criterion-ab-align, --save-baseline ab-<side>-r<run>).
set -u
T=/tmp/persia-wave8/t40; O=$T/out/ab-align; CG=/tmp/persia-wave8/cg; mkdir -p $O
fail() { echo "STOP: $*"; exit 1; }
touch $O/build.stamp
for x in base:/home/tomasito/dev/persia-wt/t40-bbench h40:/home/tomasito/dev/persia-wt/t40-h40; do s=${x%%:*}; w=${x#*:}
  cd $w && RUSTFLAGS="-C llvm-args=-align-all-functions=6" CARGO_TARGET_DIR=$T/target-align-$s $CG cargo bench -p persia-engine --bench keyword_columns --bench search --no-run > $O/build-$s.log 2>&1 || fail "build $s"
  for n in keyword_columns search; do b=$(ls -t $T/target-align-$s/release/deps/$n-* | grep -v '\.d$' | head -1); [ -x "$b" ] && [ "$b" -nt $O/build.stamp ] || fail "stale $n $s"; cp $b $T/bin/bench-$n-$s-align; done
done
(cd $T/bin && sha256sum bench-*-align) > $O/binaries.sha256; cat $O/binaries.sha256
quiet() { k=0; while [ $k -lt 30 ]; do l=$(cut -d' ' -f1 /proc/loadavg); [ "$(echo "$l < 1.0" | bc)" = 1 ] && return; sleep 10; k=$((k+1)); done; echo "load did not settle: $(cat /proc/loadavg)"; }
KW='^search_keyword_columns/(score_facet_sku|sort_sku|sort_sku_facet_sku)$'
SE='^(search_top10/phrase|search_relaxed/(facets/fill/plain|l2|l5/recency|l0/compiled_synonyms|off|facets/deep)|search_suite/term|search_single_term_split/w3/next)$'
for run in 1 2; do for side in base h40; do
  for x in "keyword_columns:$KW" "search:$SE"; do n=${x%%:*}; f=${x#*:}
    quiet; $T/machine-state.sh "before ab-align $n $side r$run" > /dev/null
    cd $T && CRITERION_HOME=$T/criterion-ab-align/$n $T/bin/bench-$n-$side-align --bench --save-baseline ab-$side-r$run "$f" > $O/$n-$side-r$run.log 2>&1; s=$?
    $T/machine-state.sh "after ab-align $n $side r$run exit $s" > /dev/null; echo "ab-align $n $side r$run exit $s $(date -Is)"; [ $s = 0 ] || exit 1
  done
done; done
echo "ab-align done $(date -Is)"
