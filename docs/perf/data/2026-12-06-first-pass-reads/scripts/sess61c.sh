#!/bin/sh
# 15.2.56, cycles by line: the third timed session, under one sleep inhibitor, a control asked for by the review
# of the first two: `main` before #172 (7c24d48), which the harness read about 5 % slower on the warm `sorted`
# row, against old (196c6b1), each at 48 relinks (shuf61m.sh's of main, shuf61.sh's of old, measured again here so
# that both sides are of one session): the counters of groups m and f, two rounds (statx61.sh s61z; old then
# main in the first, main then old in the second).
# Usage: systemd-inhibit --what=idle:sleep sess61c.sh
set -u
T=/tmp/persia-wave8/t49; O=$T/final61; S=$T/scripts
fail() { echo "STOP: $*"; exit 1; }
date '+%Y-%m-%d %H:%M:%S' > $O/sess61c.start
$S/statx61.sh s61z 2 "m f" $O/shuf/list-s61z.txt main || fail statx61
journalctl --since "$(cat $O/sess61c.start)" 2>/dev/null | grep -E 'will suspend now|PM: suspend exit' > $O/sess61c-suspend.txt
[ -s $O/sess61c-suspend.txt ] && fail "the machine suspended during the session"
echo "$(date -Is) SESS61C OK"
