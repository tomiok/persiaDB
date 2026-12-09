#!/bin/sh
# 15.2.56, cycles by line: the third timed session, under one sleep inhibitor, a control asked for by the review
# of the first two: `main` before #172 (7c24d48), which the harness read about 5 % slower on the warm `sorted`
# row, against old (196c6b1), each at 48 relinks (shuf61m.sh's of main, shuf61.sh's of old, measured again here so
# that both sides are of one session): the counters of groups m and f, two rounds (statx61.sh s61z; old then
# main in the first, main then old in the second).
# Usage: systemd-inhibit --what=idle:sleep sess61c.sh
# Corrected after its runs, from the review of #173 (2026-12-08): the suspend check stops when journalctl fails
# (it read a failure as no suspend). The committed outputs are unchanged.
# Corrected again, from the second review of #173 (2026-12-09): the journal's temp files
# are removed on every exit, by a trap (a failed search of the journal left them). The committed outputs are
# unchanged.
set -u
T=/tmp/persia-wave8/t49; O=$T/final61; S=$T/scripts
fail() { echo "STOP: $*"; exit 1; }
trap 'rm -f $O/sess61c-journal.tmp $O/sess61c-journal.err' EXIT; trap 'exit 1' HUP INT TERM
date '+%Y-%m-%d %H:%M:%S' > $O/sess61c.start
$S/statx61.sh s61z 2 "m f" $O/shuf/list-s61z.txt main || fail statx61
journalctl --since "$(cat $O/sess61c.start)" > $O/sess61c-journal.tmp 2> $O/sess61c-journal.err || { cat $O/sess61c-journal.err; rm -f $O/sess61c-journal.tmp $O/sess61c-journal.err; fail "journalctl could not be read"; }
grep -E 'will suspend now|PM: suspend exit' $O/sess61c-journal.tmp > $O/sess61c-suspend.txt; [ $? -le 1 ] || fail "the journal could not be searched"
rm -f $O/sess61c-journal.tmp $O/sess61c-journal.err
[ -s $O/sess61c-suspend.txt ] && fail "the machine suspended during the session"
echo "$(date -Is) SESS61C OK"
