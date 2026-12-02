#!/bin/sh
# after the fix-up commit: the after measurements, then the two compare runs; nothing else runs meanwhile.
set -u
T=/tmp/persia-wave8/t34
$T/after.sh > $T/after2.out 2>&1
$T/compare.sh 2 > $T/compare.out 2>&1
echo "final done $(date -Is)"
