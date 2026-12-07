#!/bin/sh
# 15.2.56 in 15.2.49's PR: the mutation check of the moved count, then remeasure57.sh, then the comparison runs.
# Run under `systemd-inhibit --what=idle:sleep` (the machine suspended during such a chain on 2026-12-07).
# Usage: chain57.sh <head sha7>
set -u
T=/tmp/persia-wave8/t49; S=$T/scripts; H=${1:?head sha7}
echo "== mutation $(date -Is)"; $S/mut49.sh $S/mutants49-run5.txt || { echo "STOP: mutation"; exit 1; }
$S/remeasure57.sh $H || exit 1
echo "== compare $(date -Is)"; $S/compare57.sh $H || { echo "STOP: compare"; exit 1; }
echo "== chain done $(date -Is)"
