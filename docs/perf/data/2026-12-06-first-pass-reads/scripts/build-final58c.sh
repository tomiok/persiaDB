#!/bin/sh
# 15.2.56, after the review: criterion's `segment` bench of persia-engine at old (196c6b1, worktree t49-base) and at
# the head, as built, for its `segment_record_reads` rows: a cache of capacity 0 takes the block cache's miss on
# every read, and the miss is now a cold function. Writes final58/SHA256SUMS-c.
# Usage: build-final58c.sh <head sha7>
set -u
T=/tmp/persia-wave8/t49; O=$T/final58; CG=/tmp/persia-wave8/cg; H=${1:?head sha7}
R=/home/tomasito/dev/persia; W=/home/tomasito/dev/persia-wt
fail() { echo "STOP: $*"; exit 1; }
[ "$(git -C $R rev-parse --short=7 HEAD)" = $H ] || fail "head is $(git -C $R rev-parse HEAD)"
git -C $R diff --quiet HEAD -- crates Cargo.toml Cargo.lock || fail "head's code differs from $H"
[ "$(git -C $W/t49-base rev-parse --short=7 HEAD)" = 196c6b1 ] || fail "old worktree"
git -C $W/t49-base diff --quiet HEAD -- crates Cargo.toml Cargo.lock || fail "old's code differs"
exe() { jq -r "select(.reason == \"compiler-artifact\" and .target.name == \"segment\" and (.target.kind | index(\"bench\"))) | .executable" $1 | tail -1; }
touch $O/stamp-c
(cd $W/t49-base && CARGO_TARGET_DIR=$T/target-base $CG cargo bench -p persia-engine --no-run --message-format=json --bench segment) > $O/build-old-segment.json 2> $O/build-old-segment.log || fail "old segment"
(cd $R && $CG cargo bench -p persia-engine --no-run --message-format=json --bench segment) > $O/build-head-segment.json 2> $O/build-head-segment.log || fail "head segment"
for j in old head; do e=$(exe $O/build-$j-segment.json); [ -x "$e" ] || fail "$j not built"; cp "$e" $O/bin/$j/segment; done
cmp -s $O/bin/old/segment $O/bin/head/segment && fail "same segment bench"
(cd $O/bin && sha256sum old/segment head/segment) | tee $O/SHA256SUMS-c
echo "BUILD-C OK $(date -Is)"
