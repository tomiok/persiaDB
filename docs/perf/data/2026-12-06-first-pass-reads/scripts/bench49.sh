#!/bin/sh
# 15.2.49: criterion before/after. Bench binaries of persia-engine (segment, database, read_only, search) built at the
# base 196c6b1 (worktree t49-base, target-base) and at the head (main checkout, its target directory), copied to bin/
# with SHA-256; then, after a quiet wait, base saves `before` and head `after`, bench by bench (base then head).
# Derived from 15.2.43's bench43.sh. Usage: bench49.sh <label> <head sha7>
set -u
T=/tmp/persia-wave8/t49; B=$T/bin; O=$T/bench; CG=/tmp/persia-wave8/cg; L=${1:?label}; H=${2:?head sha7}
R=/home/tomasito/dev/persia; W=/home/tomasito/dev/persia-wt/t49-base
fail() { echo "STOP: $*"; exit 1; }
mkdir -p $O; export CRITERION_HOME=$T/crit-$L
[ -e $CRITERION_HOME ] && fail "$CRITERION_HOME exists"
[ "$(git -C $R rev-parse --short=7 HEAD)" = $H ] || fail "head is $(git -C $R rev-parse HEAD)"
[ -z "$(git -C $R status --porcelain --untracked-files=no)" ] || fail "head tree dirty"
[ "$(git -C $W rev-parse --short=7 HEAD)" = 196c6b1 ] || fail "base not 196c6b1"
[ -z "$(git -C $W status --porcelain --untracked-files=no)" ] || fail "base tree dirty"
build() { # side dir target
  (cd $2 && CARGO_TARGET_DIR=$3 $CG cargo bench -p persia-engine --no-run --message-format=json \
    --bench segment --bench database --bench read_only --bench search) > $O/build-$1.json 2> $O/build-$1.log || fail "build $1"
  for b in segment database read_only search; do
    exe=$(jq -r "select(.reason == \"compiler-artifact\" and .target.name == \"$b\" and (.target.kind | index(\"bench\"))) | .executable" $O/build-$1.json | tail -1)
    [ -x "$exe" ] || fail "no $b for $1"
    cp "$exe" $B/$1-$b
  done
}
build base $W $T/target-base
build head $R $R/target
(cd $B && sha256sum base-segment base-database base-read_only base-search head-segment head-database head-read_only head-search) | tee $O/binaries-$L.sha256
for b in segment database read_only search; do cmp -s $B/base-$b $B/head-$b && fail "$b same binary"; done
i=0; while :; do l=$(cut -d' ' -f1 /proc/loadavg); busy=$(pgrep -x 'cargo|rustc|rust-analyzer|clippy-driver' | wc -l); [ "$busy" = 0 ] && awk "BEGIN{exit !($l < 1.5)}" && break; i=$((i+1)); [ $i -gt 360 ] && fail "not quiet"; sleep 5; done
run() { # binary filter
  for side in base head; do
    base=before; [ $side = head ] && base=after
    $T/scripts/state49.sh "before bench $L $1 $side" || fail state
    $B/$side-$1 --bench "$2" --save-baseline $base --noplot > $O/$L-$1-$side.log 2>&1 || fail "$1 $side"
    $T/scripts/state49.sh "after bench $L $1 $side" || fail state
  done
}
run segment 'segment_open'
run database 'open_13_segments'
run read_only 'read_only'
run search 'search_suite'
echo "BENCH OK $L"
