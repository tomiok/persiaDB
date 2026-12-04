#!/bin/sh
# t40 quiet session: counts at ea15c42; warm profiles and records of the base, 15.2.15 and 15.2.40 (m40.sh: r1 then
# r2 within each); the criterion baselines of 15.2.15 and 15.2.40 (bench40.sh; the base's `before`, 11:46-12:00).
set -u
T=/tmp/persia-wave8/t40; B=$T/bin
$T/machine-state.sh "final session start (nothing else runs)" > /dev/null
$T/m40.sh after40 $B/adapter-persia-h40 $B/adapter-persia-fp-h40 $B/adapter-persia-instr-h40 || exit 1
$T/m40.sh before-q $B/adapter-persia-base $B/adapter-persia-fp-base - || exit 1
$T/m40.sh after15 $B/adapter-persia-h15 $B/adapter-persia-fp-h15 - || exit 1
$T/bench40.sh after15 h15 || exit 2
$T/bench40.sh after40 h40 || exit 2
$T/machine-state.sh "final session done" > /dev/null; echo "final done $(date -Is)"
