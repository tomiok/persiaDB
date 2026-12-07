#!/bin/sh
# 15.2.49: one more head run and one more base run of compare49b.sh's binaries (checked by SHA-256), after the
# machine suspended during compare49b.sh's first base run (03:50:42 to 10:04:59) and its second head run stopped,
# disturbed four times just after the resume. Run under `systemd-inhibit --what=idle:sleep` so the machine does not
# suspend again during a run (an inhibitor lock held for the script's duration; nothing else is changed).
# Usage: systemd-inhibit --what=idle:sleep --why="compare run" compare49c.sh <head sha7>
set -u
HEAD7=${1:?head sha7}
R=/home/tomasito/dev/persia; W=/home/tomasito/dev/persia-wt/t49-base; T=/tmp/persia-wave8/t49; O=$T/compare2
P=/home/tomasito/dev/persia-wt/perf-batch1/benches/compare
fail() { echo "STOP: $*"; exit 1; }
cd $R || fail "no $R"
[ -z "$(git status --porcelain --untracked-files=no)" ] || fail "head tree dirty"
[ "$(git rev-parse --short=7 HEAD)" = $HEAD7 ] || fail "head is $(git rev-parse HEAD)"
H=$R/benches/compare/target/release; B=$T/target-base/release
sha256sum $R/target/release/persia $H/compare $H/adapter-persia $H/adapter-tantivy | cmp -s - $O/binaries-compare.sha256 || fail "head binaries changed"
sha256sum $B/persia $B/compare $B/adapter-persia $B/adapter-tantivy | cmp -s - $O/binaries-compare-base.sha256 || fail "base binaries changed"
echo "compare49c start $(date -Is)"
i=3
RES=$P/results-15.2.49b-run$i; [ -e $RES ] && fail "$RES exists"; mkdir -p $RES
$T/scripts/state49.sh "before compare run $i at head" || fail state
cd $R/benches/compare && $H/compare run --tier 200k --engines persia,tantivy --data $P/data/msmarco --work $P/data/work --results $RES --quiet-wait 1800 --persia-cli $R/target/release/persia > $O/compare-run-$i.log 2>&1
echo "compare run $i exit $? $(date -Is)"
$T/scripts/state49.sh "after compare run $i at head" || fail state
ls $RES/*.json | sed 's#.*/##' | sort | tee $O/compare-run-$i.id
RES=$P/results-15.2.49b-base-run$i; [ -e $RES ] && fail "$RES exists"; mkdir -p $RES
$T/scripts/state49.sh "before compare base run $i" || fail state
cd $W/benches/compare && $B/compare run --tier 200k --engines persia,tantivy --data $P/data/msmarco --work $P/data/work --results $RES --quiet-wait 1800 --persia-cli $B/persia > $O/compare-base-run-$i.log 2>&1
echo "compare base run $i exit $? $(date -Is)"
$T/scripts/state49.sh "after compare base run $i" || fail state
ls $RES/*.json | sed 's#.*/##' | sort | tee $O/compare-base-run-$i.id
echo "compare49c done $(date -Is)"
