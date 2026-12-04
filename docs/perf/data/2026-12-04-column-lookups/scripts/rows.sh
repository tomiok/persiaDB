#!/bin/sh
# t40: per results file given, each warm row's persia and Tantivy p50/p99 medians (with persia's range) and their
# ratios; then eligibility, commit, dirty paths, segments per repetition and the verdict line(s) of the run's raw log.
for f in "$@"; do
  id=$(jq -r .run_id $f); echo "== $id eligible $(jq -c .eligible $f) sha $(jq -r .env.git_sha $f) dirty $(jq -c .env.dirty_paths $f)"
  for row in term and phrase filtered sorted facet; do
    jq -r --arg r $row '
      def m(e; k): .summary[e]["rows.\($r).\(k)"].median;
      def rng(e; k): "\(.summary[e]["rows.\($r).\(k)"].min)-\(.summary[e]["rows.\($r).\(k)"].max)";
      "\($r) persia \(m("persia";"p50_ms")) (\(rng("persia";"p50_ms"))) / \(m("persia";"p99_ms")) (\(rng("persia";"p99_ms"))) tantivy \(m("tantivy";"p50_ms")) / \(m("tantivy";"p99_ms")) ratio \((m("persia";"p50_ms")/m("tantivy";"p50_ms")*100|round/100))x / \((m("persia";"p99_ms")/m("tantivy";"p99_ms")*100|round/100))x"' $f
  done
  echo "indexing docs/s persia $(jq '.summary.persia["indexing.docs_per_s"].median' $f) tantivy $(jq '.summary.tantivy["indexing.docs_per_s"].median' $f)"
done
