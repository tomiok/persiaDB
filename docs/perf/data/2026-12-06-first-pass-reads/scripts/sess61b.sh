#!/bin/sh
# 15.2.56, cycles by line: the second timed session, under one sleep inhibitor, after shuf61.sh was run again for
# 48 relinks a side (seeds 13 to 48 linked then; the first twelve are the first run's files): the counters of groups m
# and f on relinks s13 to s48 (statx61.sh s61y, two rounds, old then head in the first, head then old in the
# second). Taken after the first session's twelve relinks were seen: they did not settle whether the two sides'
# means differ.
# Usage: systemd-inhibit --what=idle:sleep sess61b.sh
set -u
T=/tmp/persia-wave8/t49; O=$T/final61; S=$T/scripts
fail() { echo "STOP: $*"; exit 1; }
date '+%Y-%m-%d %H:%M:%S' > $O/sess61b.start
$S/statx61.sh s61y 2 "m f" $O/shuf/list-s61y.txt || fail statx61
journalctl --since "$(cat $O/sess61b.start)" 2>/dev/null | grep -E 'will suspend now|PM: suspend exit' > $O/sess61b-suspend.txt
[ -s $O/sess61b-suspend.txt ] && fail "the machine suspended during the session"
echo "$(date -Is) SESS61B OK"
