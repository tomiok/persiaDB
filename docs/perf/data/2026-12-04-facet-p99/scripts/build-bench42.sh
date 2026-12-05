#!/bin/sh
# t42 bench binaries: build-bench42.sh <label> <worktree> <expected short sha> <patch or ->: persia-engine's segment,
# keyword_columns and search benches and persia-format's blocks bench, in target-bench-<label>; the worktree's diff must
# be the patch given (- for none). Exit status and freshness checked; binaries copied to bin/bench-<name>-<label>.
set -u
T=/tmp/persia-wave8/t42; O=$T/out; CG=/tmp/persia-wave8/cg; L=$1; W=$2; SHA=$3; P=$4
fail() { echo "STOP: $*"; exit 1; }
touch $O/build-bench-$L.stamp
[ "$(git -C $W rev-parse --short=7 HEAD)" = $SHA ] || fail "$W not at $SHA"
if [ "$P" = - ]; then [ -z "$(git -C $W status --porcelain --untracked-files=no)" ] || fail "$W dirty"; else git -C $W diff | cmp -s - $P || fail "$W diff is not $P"; fi
echo "bench build $L start $(date -Is)"
cd $W && CARGO_TARGET_DIR=$T/target-bench-$L $CG cargo bench -p persia-engine --bench segment --bench keyword_columns --bench search --no-run > $O/build-bench-$L.log 2>&1 || fail "engine bench build $L"
cd $W && CARGO_TARGET_DIR=$T/target-bench-$L $CG cargo bench -p persia-format --bench blocks --no-run > $O/build-bench-blocks-$L.log 2>&1 || fail "format bench build $L"
newest() { ls -t $1 2>/dev/null | grep -v '\.d$' | head -1; }
for n in segment keyword_columns search blocks; do b=$(newest "$T/target-bench-$L/release/deps/$n-*"); [ -x "$b" ] && [ "$b" -nt $O/build-bench-$L.stamp ] || fail "stale $n $b"; cp $b $T/bin/bench-$n-$L || fail "copy $n"; done
(cd $T/bin && sha256sum bench-segment-$L bench-keyword_columns-$L bench-search-$L bench-blocks-$L) > $O/binaries-bench-$L.sha256; cat $O/binaries-bench-$L.sha256; echo "bench build $L done $(date -Is)"
