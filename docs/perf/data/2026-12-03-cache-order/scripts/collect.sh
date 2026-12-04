#!/bin/sh
# Copies the session's text data into the two data directories (no perf.data, no perf script dumps, no criterion
# baselines). Usage: collect.sh 39 | 14
set -eu
R=/home/tomasito/dev/persia; T=/tmp/persia-wave8/t39; O=$T/out
case $1 in
39)
  D=$R/docs/perf/data/2026-12-03-cache-order; mkdir -p $D/prof $D/perf $D/ab $D/ab-align $D/mutations $D/scripts
  cp $O/machine-state.log $O/passes-before.csv $O/passes-after.csv $O/lookups-after.csv $O/criterion-before.log $O/criterion-after.log $O/criterion-compare.csv $D/
  cp $O/counters-base-r1.txt $O/counters-base-r2.txt $O/counters-head-r1.txt $O/counters-head-r2.txt $D/
  cp $O/binaries-before.sha256 $O/binaries-after.sha256 $O/binaries-align.sha256 $O/binaries-compare.sha256 $O/binaries-compare-base.sha256 $D/
  cp $O/build-base.out $O/build-after.out $O/build-align.out $O/before.out $O/after.out $O/ab.out $O/ab-align.out $O/compare.out $D/
  cp $O/compare-run-1.log $O/compare-run-2.log $O/compare-base-run-1.log $O/compare-base-run-2.log $O/compare-status.txt $O/compare-status-after.txt $O/compare-rows.txt $O/sha256-*.txt $D/
  for f in $O/prof/before-* $O/prof/after-*; do case $f in *.err) ;; *) cp $f $D/prof/;; esac; done
  for f in $O/perf/*.summary $O/perf/*.fold $O/perf/*.json; do cp $f $D/perf/; done
  cp $O/ab/*.log $O/ab/table.csv $O/ab/nm-base.txt $O/ab/nm-head.txt $D/ab/
  cp $O/ab-align/*.log $O/ab-align/table.csv $D/ab-align/
  cp $O/mutations/summary.txt $O/mutations/*.diff $O/mutations/*.test.log $D/mutations/
  cp $T/build-base.sh $T/rows.sh $T/perf-rows.sh $T/fold39.sh $T/passes.sh $T/lookups.sh $T/before.sh $T/build-after.sh $T/after.sh $T/mutate.sh $T/ab.sh $T/ab-table.sh $T/build-align.sh $T/ab-align.sh $T/compare.sh $T/machine-state.sh $T/instr.awk $T/instr2.awk $T/collect.sh $D/scripts/
  cp $O/instr.patch $O/instr-head.patch $D/scripts/
  ;;
14)
  D=$R/docs/perf/data/2026-12-03-sorted-facet-profile; mkdir -p $D/prof $D/perf $D/count $D/bench $D/scripts
  cp $O/machine-state.log $O/p14.out $O/build-14.out $D/
  cat $O/binaries-14.sha256 $O/binaries-instr14.sha256 > $D/binaries.sha256; grep -E "adapter-persia-(head|fp-head)$|search-head$" $O/binaries-after.sha256 >> $D/binaries.sha256
  cp $O/p14/prof/*.json $D/prof/
  for f in $O/p14/perf/*.self.txt $O/p14/perf/*.classified.txt $O/p14/perf/*.incl.txt $O/p14/perf/*.window $O/p14/perf/*.unpack-stacks.txt $O/p14/perf/*-fp-r1.fold.txt $O/p14/perf/*.json; do cp $f $D/perf/; done
  cp $O/p14/count/* $D/count/; rm -f $D/count/*.err
  cp $O/p14/bench/*.log $O/p14/bench-table.txt $D/bench/
  cp $T/p14.sh $T/build-14.sh $T/count.sh $T/perf-bench.sh $T/classify14.awk $T/incl14.sh $T/fold14.sh $T/ab-table.sh $T/machine-state.sh $T/collect.sh $O/13seg.patch $O/instr14.patch $D/scripts/
  ;;
esac
du -sh $D; find $D -type f | wc -l; find $D -size +1M
