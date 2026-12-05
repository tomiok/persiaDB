#!/bin/sh
# t42 timing phase 1: records at the head (h42), the rows' A/B base / head / SAMPLE_READS=4, criterion base, head, s4.
set -u
T=/tmp/persia-wave8/t42
until [ "$(cut -d' ' -f1 /proc/loadavg | cut -d. -f1)" -lt 1 ]; do sleep 5; done
$T/scripts/rec42.sh h42 $T/bin/adapter-persia-h42 $T/bin/adapter-persia-fp-h42 > $T/out/rec42-h42.out 2>&1 || { echo "STOP rec42"; exit 1; }
echo "rec42 h42 done $(date -Is)"
$T/scripts/ab42b.sh $T/out/ab2 base=$T/bin/adapter-persia-base h42=$T/bin/adapter-persia-h42 s4=$T/bin/adapter-persia-s4 > $T/out/ab2.out 2>&1 || { echo "STOP ab2"; exit 1; }
echo "ab2 done $(date -Is)"
mkdir -p $T/out/bench
for x in t42-base:base t42-head:head t42-s4:s4; do $T/scripts/bench42.sh ${x%%:*} ${x#*:} || { echo "STOP bench ${x}"; exit 1; }; done
echo "timing1 done $(date -Is)"
