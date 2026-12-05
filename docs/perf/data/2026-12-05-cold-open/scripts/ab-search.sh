#!/bin/sh
# t13: search_suite A/B, the base (548f132, its own worktree and target dir) and the head (5785790) alternating
# base, head, base, head, the binaries copied to bin/ (SHA-256 in binaries-search-ab.sha256). Usage: ab-search.sh <label>
set -u
T=/tmp/persia-wave8/t12; O=$T/out/ab; S=$T/scripts; L=$1
mkdir -p $O; export CRITERION_HOME=$T/crit-ab-$L
i=0; while :; do l=$(cut -d' ' -f1 /proc/loadavg); busy=$(pgrep -x 'cargo|rustc|rust-analyzer|clippy-driver' | wc -l); [ "$busy" = 0 ] && awk "BEGIN{exit !($l < 1.5)}" && break; i=$((i+1)); [ $i -gt 360 ] && { echo "STOP: not quiet"; exit 1; }; sleep 5; done
for r in 1 2; do for side in base head; do
  $S/machine-state.sh "before ab $L $side $r"
  $T/bin/search-$side --bench search_suite --warm-up-time 1 --measurement-time 3 --save-baseline $side-$r > $O/$L-$side-$r.log 2>&1 || { echo "STOP: $side $r"; exit 1; }
  $S/machine-state.sh "after ab $L $side $r"
done; done
echo "AB OK $L"
