#!/bin/sh
# 15.2.56, cycles by line: the second timed session, under one sleep inhibitor, after shuf61.sh was run again for
# 48 relinks a side (seeds 13 to 48 linked then; the first twelve are the first run's files): the counters of groups m
# and f on relinks s13 to s48 (statx61.sh s61y, two rounds, old then head in the first, head then old in the
# second). Taken after the first session's twelve relinks were seen: they did not settle whether the two sides'
# means differ.
# Usage: systemd-inhibit --what=idle:sleep sess61b.sh
# Corrected after its runs, from the review of #173 (2026-12-08): the suspend check stops when journalctl fails
# (it read a failure as no suspend). The committed outputs are unchanged.
# Corrected again, from the second review of #173 (2026-12-09): the journal's temp files
# are removed on every exit, by a trap (a failed search of the journal left them). The committed outputs are
# unchanged.
set -u
T=/tmp/persia-wave8/t49; O=$T/final61; S=$T/scripts
fail() { echo "STOP: $*"; exit 1; }
trap 'rm -f $O/sess61b-journal.tmp $O/sess61b-journal.err' EXIT; trap 'exit 1' HUP INT TERM
date '+%Y-%m-%d %H:%M:%S' > $O/sess61b.start
$S/statx61.sh s61y 2 "m f" $O/shuf/list-s61y.txt || fail statx61
journalctl --since "$(cat $O/sess61b.start)" > $O/sess61b-journal.tmp 2> $O/sess61b-journal.err || { cat $O/sess61b-journal.err; rm -f $O/sess61b-journal.tmp $O/sess61b-journal.err; fail "journalctl could not be read"; }
grep -E 'will suspend now|PM: suspend exit' $O/sess61b-journal.tmp > $O/sess61b-suspend.txt; [ $? -le 1 ] || fail "the journal could not be searched"
rm -f $O/sess61b-journal.tmp $O/sess61b-journal.err
[ -s $O/sess61b-suspend.txt ] && fail "the machine suspended during the session"
echo "$(date -Is) SESS61B OK"
