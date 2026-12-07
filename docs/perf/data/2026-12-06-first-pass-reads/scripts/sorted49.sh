#!/bin/sh
# 15.2.49: the warm `sorted` row alone, many alternations. Each run: the driver opens the 200k index (page cache
# warm, the file read first) and runs the harness's 200 `sorted` queries nine times; pass 0 fills the block cache,
# passes 1 to 8 are the warm row. Sides alternate base, head, head, base, for <n> rounds, read-write then
# read-only, on the pair of binaries given (base head, e.g. `base head` or `abase ahead` for the aligned rebuilds).
# Output: one line per run (round, order, side, mode, the p50 of the run's 1 600 warm queries in ms, their summed
# ms, block-cache misses of the warm passes). Usage: sorted49.sh <label> <n> <base bin> <head bin>
set -u
T=/tmp/persia-wave8/t49; F=$T/idx/bench.persia; L=${1:?label}; N=${2:?rounds}; A=${3:?base}; H=${4:?head}
fail() { echo "STOP: $*"; exit 1; }
O=$T/runs/$L.tsv; [ -e $O ] && fail "$O exists"
i=0; while :; do l=$(cut -d' ' -f1 /proc/loadavg); busy=$(pgrep -x 'cargo|rustc|rust-analyzer|clippy-driver' | wc -l); [ "$busy" = 0 ] && awk "BEGIN{exit !($l < 1.0)}" && break; i=$((i+1)); [ $i -gt 360 ] && fail "not quiet"; sleep 5; done
$T/scripts/state49.sh "before $L" || fail state
date -Is > $T/runs/$L.start
cat $F > /dev/null
for mode in rw ro; do
  ro=""; [ $mode = ro ] && ro="--read-only"
  k=1; while [ $k -le $N ]; do j=0
    for side in $A $H $H $A; do j=$((j+1))
      $T/bin/first_pass-$side $F $ro --passes 9 --kinds sorted | jq -s -r --arg k $k --arg j $j --arg s $side --arg m $mode \
        'map(select(.id != null and .pass >= 1)) | [$k, $j, $s, $m, (map(.ms) | sort | .[((length * 0.5) | ceil) - 1]), (map(.ms) | add | . * 100 | round / 100), (map(.misses) | add), length] | @tsv' >> $O || fail "run $side"
    done; k=$((k+1))
  done
done
date -Is > $T/runs/$L.end
$T/scripts/state49.sh "after $L" || fail state
echo "SORTED OK $O"
