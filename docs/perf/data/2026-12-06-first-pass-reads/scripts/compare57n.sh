#!/bin/sh
# 15.2.56: the machine was in use and compare57.sh's two base runs stopped as disturbed. An alternating A/B of the same
# binaries in the same session, persia only, with --allow-noisy: the results are INELIGIBLE for a verdict and are read
# for one thing, the warm `sorted` row of the head against the base under the same conditions.
# Order: base, head, base, head. Usage: systemd-inhibit --what=idle:sleep compare57n.sh <head sha7>
set -u
HEAD7=${1:?head sha7}
R=/home/tomasito/dev/persia; W=/home/tomasito/dev/persia-wt/t49-base; T=/tmp/persia-wave8/t49; O=$T/compare3
P=/home/tomasito/dev/persia-wt/perf-batch1/benches/compare
fail() { echo "STOP: $*"; exit 1; }
cd $R || fail "no $R"
[ -z "$(git status --porcelain --untracked-files=no)" ] || fail "head tree dirty"
[ "$(git rev-parse --short=7 HEAD)" = $HEAD7 ] || fail "head is $(git rev-parse HEAD)"
H=$R/benches/compare/target/release; B=$T/target-base/release
sha256sum $R/target/release/persia $H/compare $H/adapter-persia $H/adapter-tantivy | cmp -s - $O/binaries-compare.sha256 || fail "head binaries changed"
sha256sum $B/persia $B/compare $B/adapter-persia $B/adapter-tantivy | cmp -s - $O/binaries-compare-base.sha256 || fail "base binaries changed"
echo "compare57n start $(date -Is)"
for i in 1 2; do
  RES=$P/results-15.2.56-noisy-base-$i; [ -e $RES ] && fail "$RES exists"; mkdir -p $RES
  $T/scripts/state49.sh "before noisy compare base $i" || fail state
  cd $W/benches/compare && $B/compare run --tier 200k --engines persia --allow-noisy --data $P/data/msmarco --work $P/data/work --results $RES --quiet-wait 60 --persia-cli $B/persia > $O/noisy-base-$i.log 2>&1
  echo "noisy base $i exit $? $(date -Is)"
  $T/scripts/state49.sh "after noisy compare base $i" || fail state
  RES=$P/results-15.2.56-noisy-head-$i; [ -e $RES ] && fail "$RES exists"; mkdir -p $RES
  $T/scripts/state49.sh "before noisy compare head $i" || fail state
  cd $R/benches/compare && $H/compare run --tier 200k --engines persia --allow-noisy --data $P/data/msmarco --work $P/data/work --results $RES --quiet-wait 60 --persia-cli $R/target/release/persia > $O/noisy-head-$i.log 2>&1
  echo "noisy head $i exit $? $(date -Is)"
  $T/scripts/state49.sh "after noisy compare head $i" || fail state
done
echo "compare57n done $(date -Is)"
