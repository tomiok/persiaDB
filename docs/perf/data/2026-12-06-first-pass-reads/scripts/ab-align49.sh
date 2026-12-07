#!/bin/sh
# 15.2.49: placement check of the rows that read slower in ab1 (derived from 15.2.43's ab-align43.sh): the search and read_only benches rebuilt at the base
# and the head with every function 64-byte aligned (-C llvm-args=-align-all-functions=6), each in its own target
# directory, run base, head, head, base after a quiet wait. Usage: ab-align49.sh <head sha7>
set -u
T=/tmp/persia-wave8/t49; B=$T/bin; O=$T/bench; CG=/tmp/persia-wave8/cg; H=${1:?head}
R=/home/tomasito/dev/persia; W=/home/tomasito/dev/persia-wt/t49-base
fail() { echo "STOP: $*"; exit 1; }
[ "$(git -C $R rev-parse --short=7 HEAD)" = $H ] || fail head
export CRITERION_HOME=$T/crit-align; [ -e $CRITERION_HOME ] && fail exists
build() { # side dir target
  (cd $2 && RUSTFLAGS="-C llvm-args=-align-all-functions=6" CARGO_TARGET_DIR=$3 $CG cargo bench -p persia-engine --no-run \
    --message-format=json --bench search --bench read_only) > $O/align-build-$1.json 2> $O/align-build-$1.log || fail "build $1"
  for b in search read_only; do
    exe=$(jq -r "select(.reason == \"compiler-artifact\" and .target.name == \"$b\" and (.target.kind | index(\"bench\"))) | .executable" $O/align-build-$1.json | tail -1)
    [ -x "$exe" ] || fail "no $b"; cp "$exe" $B/align-$1-$b
  done
}
build base $W $T/target-align-base
build head $R $T/target-align-head
(cd $B && sha256sum align-*) | tee $O/binaries-align.sha256
i=0; while :; do l=$(cut -d' ' -f1 /proc/loadavg); busy=$(pgrep -x 'cargo|rustc|rust-analyzer|clippy-driver' | wc -l); [ "$busy" = 0 ] && awk "BEGIN{exit !($l < 1.5)}" && break; i=$((i+1)); [ $i -gt 360 ] && fail "not quiet"; sleep 5; done
k=0; for side in base head head base; do k=$((k+1))
  $T/scripts/state49.sh "before align $side $k" || fail state
  $B/align-$side-read_only --bench 'read_only/reopen_13_segments$' --save-baseline al-$k-$side --noplot > $O/align-read_only-$k-$side.log 2>&1
  $B/align-$side-search --bench 'search_suite/(term|sorted)$' --save-baseline al-$k-$side --noplot > $O/align-search-$k-$side.log 2>&1
  $T/scripts/state49.sh "after align $side $k" || fail state
done
for f in $(find $CRITERION_HOME -name estimates.json -path '*al-1-base*' | sort); do
  d=$(dirname $(dirname $f)); printf '%-28s' "${d#$CRITERION_HOME/}"
  for s in al-1-base al-2-head al-3-head al-4-base; do jq -r '.median.point_estimate' $d/$s/estimates.json | awk '{printf " %10.3f", ($1>1e6)?$1/1e6:$1/1e3}'; done; echo
done | tee $O/align-table.txt
echo "ALIGN OK"
