#!/bin/sh
# t42 timing phase 2 (final head 3800161): records, the rows' A/B base / head / SAMPLE_READS=4, the criterion "after"
# baselines (t42-final), the SAMPLE_READS=4 criterion A/B.
set -u
T=/tmp/persia-wave8/t42
until [ "$(cut -d' ' -f1 /proc/loadavg | cut -d. -f1)" -lt 1 ]; do sleep 5; done
$T/scripts/rec42.sh hf $T/bin/adapter-persia-hf $T/bin/adapter-persia-fp-hf > $T/out/rec42-hf.out 2>&1 || { echo "STOP rec42"; exit 1; }
echo "rec42 hf done $(date -Is)"
$T/scripts/ab42b.sh $T/out/ab3 base=$T/bin/adapter-persia-base hf=$T/bin/adapter-persia-hf s4f=$T/bin/adapter-persia-s4f > $T/out/ab3.out 2>&1 || { echo "STOP ab3"; exit 1; }
echo "ab3 done $(date -Is)"
$T/scripts/bench42.sh t42-final hf || { echo "STOP bench final"; exit 1; }
$T/scripts/benchs4.sh || { echo "STOP benchs4"; exit 1; }
echo "timing2 done $(date -Is)"
