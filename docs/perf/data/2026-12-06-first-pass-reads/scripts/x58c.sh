#!/bin/sh
# 15.2.56, after the review of §9.10: two things the first sessions did not measure, old (196c6b1) against the head.
#   1. the driver's warm pass over every row (t49r's protocol: 7 warm runs of five passes a side, read-write and
#      read-only): the [T]'s "no other warm row slower" in a second binary;
#   2. criterion's segment_record_reads (id_of and document; a cache of capacity 0, of one block, of all): with a
#      capacity of 0 every read takes the block cache's miss, which is now a cold function. Old, head, head, old,
#      old, head, as built.
# Usage: systemd-inhibit --what=idle:sleep x58c.sh
set -u
T=/tmp/persia-wave8/t49; O=$T/final58; B=$O/bin; S=$T/scripts
fail() { echo "STOP: $*"; exit 1; }
(cd $B && sha256sum -c --quiet $O/SHA256SUMS && sha256sum -c --quiet $O/SHA256SUMS-c) || fail "binaries changed"
cmp -s $B/head/first_pass $T/bin/first_pass-head || fail "first_pass-head"; cmp -s $B/old/first_pass $T/bin/first_pass-base || fail "first_pass-base"
i=0; while :; do l=$(cut -d' ' -f1 /proc/loadavg); busy=$(pgrep -x 'cargo|rustc|rust-analyzer|clippy-driver' | wc -l); [ "$busy" = 0 ] && awk "BEGIN{exit !($l < 1.0)}" && break; i=$((i+1)); [ $i -gt 360 ] && fail "not quiet"; sleep 5; done
echo "$(date -Is) x58c start"
$S/run49.sh t59r 0 7 base-rw-pass5 head-rw-pass5 base-ro-pass5 head-ro-pass5 || fail t59r
export CRITERION_HOME=$T/crit-final58c; [ -e $CRITERION_HOME ] && fail "$CRITERION_HOME exists"
k=0; for side in old head head old old head; do k=$((k+1))
  $S/state49.sh "before segment_record_reads $side $k" > /dev/null || fail state
  $B/$side/segment --bench 'segment_record_reads' --save-baseline r$k-$side --noplot > $O/segment-$k-$side.log 2>&1 || fail "segment $side"
  $S/state49.sh "after segment_record_reads $side $k" > /dev/null || fail state
done
{ echo "segment_record_reads, as built: row, side, the three runs' medians (ns per 1 000 reads / 1 000 = us) in the order taken"
  for f in $(find $CRITERION_HOME -name estimates.json -path '*/r1-old/*' | sort); do
    d=$(dirname $(dirname $f)); row=${d#$CRITERION_HOME/}
    for side in old head; do
      v=$(k=1; while [ $k -le 6 ]; do e=$d/r$k-$side/estimates.json; [ -e $e ] && jq -r ".median.point_estimate / 1000" $e; k=$((k+1)); done)
      printf '%s\t%s\t%s\n' "$row" $side "$(echo "$v" | awk '{printf "%.2f ", $1}')"
    done
  done; } | tee $O/segment-table.txt
echo "$(date -Is) X58C OK"
