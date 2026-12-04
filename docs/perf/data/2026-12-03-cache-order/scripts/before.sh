#!/bin/sh
# 15.2.39 before: on origin/main e18bd82, rows r1 (plain, instrumented, instrumented without compaction), the
# frame-pointer records r1 (term, and), then rows r2 and records r2.
set -u
T=/tmp/persia-wave8/t39; B=$T/bin
echo "before start $(date -Is)"
$T/machine-state.sh "before chain start (origin/main e18bd82 binaries)"
for r in 1 2; do
  $T/rows.sh before $r base=$B/adapter-persia-base instr=$B/adapter-persia-instr instr=$B/adapter-persia-instr,nocompact || exit 1
  for row in term and; do $T/perf-rows.sh before $r fp $B/adapter-persia-fp $row || exit 2; done
done
$T/machine-state.sh "before chain done"
echo "before done $(date -Is)"
