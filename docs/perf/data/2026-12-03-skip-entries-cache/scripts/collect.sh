#!/bin/sh
# 15.2.38 / 15.2.37: copies the session's text data into the repo's data directories (no perf.data, no binaries).
set -eu
T=/tmp/persia-wave8/t38; O=$T/out; R=/home/tomasito/dev/persia
D=$R/docs/perf/data/2026-12-03-skip-entries-cache; S=$R/docs/perf/data/2026-12-03-short-lists
mkdir -p $D/self-time $D/profile-json $D/annotate $D/callgraph $D/criterion $D/ab $D/ab-align $D/or $D/mutations $D/scripts $S
cp $O/counters-base-r1.txt $O/counters-base-r2.txt $O/counters-head-r1.txt $O/counters-head-r2.txt $D/
cp $O/cycles-per-query.csv $O/classified.csv $O/groups.csv $O/decode-whole.csv $O/lookups-transcribed.csv $D/
cp $O/self-time/*.txt $D/self-time/
for f in $O/perf/*.json $O/perf/*.window; do cp $f $D/profile-json/; done
grep -E "^\s+[0-9]+\.[0-9]+ +:" $O/annotate/base-r1-p50000-load_entries.full.txt | sort -rn | head -40 > $D/annotate/base-r1-p50000-load_entries.txt
grep -E "^\s+[0-9]+\.[0-9]+ [a-z_]+\.rs:[0-9]+$" $O/annotate/base-r1-p50000-load_entries.full.txt | sort -rn > $D/annotate/base-r1-p50000-load_entries-by-line.txt
cp $O/callgraph/*.fold.txt $O/callgraph/*.json $D/callgraph/
for f in $O/callgraph/*-cg-r*.children.txt; do head -40 $f > $D/callgraph/$(basename $f); done
cp $O/criterion-before.log $O/criterion-after.log $D/criterion/
cp $O/ab/*.log $D/ab/; cp $O/ab-align/*.log $D/ab-align/
cp $O/or/base.self.txt $O/or/head.self.txt $D/or/
cp $T/mut/summary.txt $D/mutations/
for f in $T/mut/*.log; do grep -E "^test .* FAILED$|^---- |panicked at|^test result" $f > $D/mutations/$(basename $f .log).txt || true; done
cp $O/binaries-base.sha256 $O/binaries-head.sha256 $O/binaries-align.sha256 $D/
(cd $T/bin && sha256sum adapter-persia-base-fp) > $D/binaries-attribution.sha256
cp $O/machine-state.log $D/
cp $T/before.out $T/after.out $T/attr.out $T/ab.out $T/ab-align.out $T/compare.out $D/
cp $T/before.sh $T/after.sh $T/ab.sh $T/ab-align.sh $T/compare.sh $T/mutate.sh $T/perf-from.sh $T/derive.sh $T/classify.awk \
   $T/machine-state.sh $T/groups.sh $T/decode-whole.sh $T/fold.sh $T/callgraph.sh $T/callgraph-fp.sh $T/collect.sh $D/scripts/
cp $O/short-lists-*.txt $O/binaries-t37.sha256 $S/
grep "short-lists" $O/machine-state.log > $S/machine-state.log
du -sh $D $S
mkdir -p $D/termrow
cp $O/termrow/*.self.txt $O/termrow/*.json $O/termrow/base-fp.fold.txt $D/termrow/
cp $O/compare-run-1.log $O/compare-run-2.log $O/compare-base-run-1.log $O/compare-base-run-2.log $O/compare-status.txt $O/compare-status-after.txt $O/binaries-compare.sha256 $O/binaries-compare-base.sha256 $O/sha256-2026-12-03T*.txt $D/
cp $O/machine-state.log $D/
grep "short-lists" $O/machine-state.log > $S/machine-state.log
du -sh $D $S
