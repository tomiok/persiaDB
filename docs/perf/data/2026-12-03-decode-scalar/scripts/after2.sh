#!/bin/sh
# 15.2.35 "after", resumed: after.sh's binary grep missed the main checkout's relative paths, so its counters and
# criterion did not run (exit 127). The builds are the same (no source change since, no cargo here): copy, then the
# counters twice, criterion against t35-before, two perf records of `from` in the before chain's order.
set -u
R=/home/tomasito/dev/persia; T=/tmp/persia-wave8/t35; O=$T/out
P=/home/tomasito/dev/persia-wt/perf-batch1/benches/compare
cd $R || exit 1
H=$(git rev-parse --short HEAD)
echo "after2 start $(date -Is) head $(git rev-parse HEAD) dirty $(git status --porcelain --untracked-files=no | wc -l)"
cp $R/$(grep -o '[^ (]*release/deps/search-[0-9a-f]*' $O/build-bench-head.log | tail -1) $T/bin/search-$H
cp $R/$(grep -o '[^ (]*release/deps/search_counters-[0-9a-f]*' $O/build-counters-head.log | tail -1) $T/bin/counters-$H
(cd $T/bin && sha256sum search-$H adapter-persia-$H counters-$H) > $O/binaries-$H.sha256; cat $O/binaries-$H.sha256
IDX=$P/data/work/profile-persia-t33-after; Q=$P/data/msmarco/200k/queries-1.jsonl
echo "index $(du -sb $IDX)"
for i in 1 2; do
  $T/machine-state.sh "before counters $H r$i"
  PERSIA_PROFILE_INDEX=$IDX/bench.persia PERSIA_PROFILE_QUERIES=$Q $T/bin/counters-$H --ignored --nocapture --exact counters_on_the_200k_index > $O/counters-$H-r$i.txt 2>&1; echo "counters $H r$i exit $? $(date -Is)"
done
n=0; while [ $n -lt 30 ]; do l=$(cut -d' ' -f1 /proc/loadavg); if [ "$(echo "$l < 1.0" | bc)" = 1 ]; then break; fi; sleep 10; n=$((n+1)); done
$T/machine-state.sh "before criterion $H against t35-before"
cd $T && CRITERION_HOME=$T/criterion $T/bin/search-$H --bench --baseline t35-before 'search_single_term_split|search_fixed_cost/term/current/execute|search_top10/|search_relaxed/' > $O/criterion-after-$H.log 2>&1; echo "criterion after exit $? $(date -Is)"
$T/machine-state.sh "after criterion $H"
$T/perf-from.sh $H 1 $T/bin/adapter-persia-$H 5364 42
$T/perf-from.sh $H 2 $T/bin/adapter-persia-$H 5364 42
$T/machine-state.sh "after2 chain done"
echo "after2 done $(date -Is)"
