#!/bin/sh
# 15.2.49: read back the profiling state (never changes it), append it with its time to the leaf's log, and fail
# when it is not governor performance, perf_event_paranoid 1, kptr_restrict 1. Usage: state49.sh <note>
CSV=/home/tomasito/dev/persia/docs/perf/data/2026-12-06-first-pass-reads/profiling-state.csv
[ -w /tmp/persia-wave8/t49/state-phase2.csv ] || echo "time,governor,perf_event_paranoid,kptr_restrict,note" > /tmp/persia-wave8/t49/state-phase2.csv
s=$(/tmp/persia-wave8/state /tmp/persia-wave8/t49/state-phase2.csv "$1 load1=$(cut -d' ' -f1 /proc/loadavg)")
echo "$s"
case $s in *,performance,1,1,*) exit 0;; *) echo "STOP: profiling state: $s"; exit 1;; esac
