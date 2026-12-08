#!/bin/sh
# 15.2.56, the hit/miss split, after build-final58.sh: criterion's `search` bench of persia-engine for the leaf's
# [T] ("criterion's search_suite rows under A/B"): main (7c24d48, worktree t57-main) and head as built, head with
# every function aligned. Old's are bench49.sh's and ab-align49.sh's (base-search, align-base-search), checked
# against the SHA-256 recorded when they were built. Appends to final58/SHA256SUMS.
# Usage: build-final58b.sh <head sha7>
set -u
T=/tmp/persia-wave8/t49; B=$T/bin; O=$T/final58; CG=/tmp/persia-wave8/cg; H=${1:?head sha7}
R=/home/tomasito/dev/persia; W=/home/tomasito/dev/persia-wt; AL="-C llvm-args=-align-all-functions=6"
fail() { echo "STOP: $*"; exit 1; }
[ "$(git -C $R rev-parse --short=7 HEAD)" = $H ] || fail "head is $(git -C $R rev-parse HEAD)"
[ -z "$(git -C $R status --porcelain --untracked-files=no)" ] || fail "head tree dirty"
[ "$(git -C $W/t57-main rev-parse --short=7 HEAD)" = 7c24d48 ] || fail "main worktree"
grep -q BUILD.OK $T/build-final58.out || fail "build-final58.sh did not finish"
exe() { jq -r "select(.reason == \"compiler-artifact\" and .target.name == \"search\" and (.target.kind | index(\"bench\"))) | .executable" $1 | tail -1; }
[ "$(sha256sum < $B/base-search | cut -d' ' -f1)" = "$(grep ' base-search$' $T/bench/binaries-after49.sha256 | cut -d' ' -f1)" ] || fail "base-search changed"
[ "$(sha256sum < $B/align-base-search | cut -d' ' -f1)" = "$(grep ' align-base-search$' $T/bench/binaries-align.sha256 | cut -d' ' -f1)" ] || fail "align-base-search changed"
cp $B/base-search $O/bin/old/search; cp $B/align-base-search $O/bin/old/search-aligned
[ -e $O/stamp-b ] || touch $O/stamp-b
(cd $W/t57-main && CARGO_TARGET_DIR=$T/target-main $CG cargo bench -p persia-engine --no-run --message-format=json --bench search) > $O/build-main-search.json 2> $O/build-main-search.log || fail "main search"
(cd $R && $CG cargo bench -p persia-engine --no-run --message-format=json --bench search) > $O/build-head-search.json 2> $O/build-head-search.log || fail "head search"
(cd $R && RUSTFLAGS="$AL" CARGO_TARGET_DIR=$T/target-align-head $CG cargo bench -p persia-engine --no-run --message-format=json --bench search) > $O/build-head-search-aligned.json 2> $O/build-head-search-aligned.log || fail "head aligned search"
for j in main-search head-search head-search-aligned; do e=$(exe $O/build-$j.json); [ -x "$e" ] && [ "$e" -nt $O/stamp-b ] || fail "$j not built"; done
cp "$(exe $O/build-main-search.json)" $O/bin/main/search
cp "$(exe $O/build-head-search.json)" $O/bin/head/search
cp "$(exe $O/build-head-search-aligned.json)" $O/bin/head/search-aligned
for s in old main head; do for t in old main head; do [ $s = $t ] || { cmp -s $O/bin/$s/search $O/bin/$t/search && fail "$s and $t have the same search"; }; done; done
cmp -s $O/bin/old/search-aligned $O/bin/head/search-aligned && fail "same aligned search"
(cd $O/bin && sha256sum old/search old/search-aligned main/search head/search head/search-aligned) | tee -a $O/SHA256SUMS
echo "BUILD-B OK $(date -Is)"
