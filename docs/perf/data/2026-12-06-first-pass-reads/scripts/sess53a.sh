#!/bin/sh
# 15.2.53 step 1, the timed session (one command under a sleep inhibitor): every binary checked by SHA-256, then
#   t53a  7 cold iterations, the cold pass, no instrumentation: 196c6b1 (base) and main 2fcd79d5, read-write and
#         read-only (p50 / p99 by row, and each query's disk requests and sectors)
#   t53b  5 cold iterations, the read log without probes, read-write: base-i, main-i, and 15.2.49's instr build
#         (instr49, the same log at 196c6b1 as §9.4 read it)
#   t53c  3 cold iterations, the read log with the page-cache probes (P53_PROBE), read-write and read-only
set -u
T=/tmp/persia-wave8/t53
fail() { echo "STOP: $*"; exit 1; }
(cd $T/bin && sha256sum -c --quiet $T/build/binaries.sha256) || fail "binaries"
$T/scripts/run53.sh t53a 7 0 base-rw-pass main-rw-pass base-ro-pass main-ro-pass || fail t53a
$T/scripts/run53.sh t53b 5 0 base-i-rw-pass main-i-rw-pass instr49-rw-pass || fail t53b
$T/scripts/run53.sh t53c 3 0 base-i+probe-rw-pass main-i+probe-rw-pass base-i+probe-ro-pass main-i+probe-ro-pass || fail t53c
(cd $T/bin && sha256sum -c --quiet $T/build/binaries.sha256) || fail "binaries after"
echo SESSION OK
