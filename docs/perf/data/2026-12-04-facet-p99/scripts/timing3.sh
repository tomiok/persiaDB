#!/bin/sh
# t42 timing phase 3 (final head cb8390e): records, criterion after (t42-final2) and the base again (t42-base2), then
# the base worktree's bench-width patch reverted and the four compare runs (compare42.sh: head, base, head, base).
set -u
T=/tmp/persia-wave8/t42; W=/home/tomasito/dev/persia-wt/t42-base
until [ "$(cut -d' ' -f1 /proc/loadavg | cut -d. -f1)" -lt 1 ]; do sleep 5; done
$T/scripts/rec42.sh hf2 $T/bin/adapter-persia-hf2 $T/bin/adapter-persia-fp-hf2 > $T/out/rec42-hf2.out 2>&1 || { echo "STOP rec42"; exit 1; }
echo "rec42 hf2 done $(date -Is)"
$T/scripts/bench42.sh t42-final2 hf2 || { echo "STOP bench final2"; exit 1; }
$T/scripts/bench42.sh t42-base2 base || { echo "STOP bench base2"; exit 1; }
git -C $W diff | cmp -s - $T/scripts/base-bench-widths.patch || { echo "STOP: base diff unexpected"; exit 1; }
git -C $W checkout -q -- crates/persia-format/benches/blocks.rs
[ -z "$(git -C $W status --porcelain --untracked-files=no)" ] || { echo "STOP: base still dirty"; exit 1; }
$T/scripts/compare42.sh || { echo "STOP compare"; exit 1; }
echo "timing3 done $(date -Is)"
