#!/bin/sh
# 15.2.56, cycles by line, the maintainer's step E (b): the head's unaligned relinks against old's, as the aligned
# ones were measured. Old (196c6b1) against head (4f00e71), each on its adapter built for its package alone as
# built (tag alone), on its 48 relinks of that build with the sections shuffled (shuf61u.sh; tags s1 to s48; old's
# are the fifth session's binaries, measured again here) and on its adapter as the harness runs it (tag ws; the
# head's built by build61h.sh). The counters of groups m and f, two rounds (statx61.sh s61u; old then head in the
# first, head then old in the second). Run under one sleep inhibitor together with sess61g.sh.
# Usage: systemd-inhibit --what=idle:sleep sess61f.sh
# Corrected after its runs, from the second review of #173 (2026-12-09): the journal's temp files
# are removed on every exit, by a trap (a failed search of the journal left them). The committed outputs are
# unchanged.
set -u
T=/tmp/persia-wave8/t49; O=$T/final61; S=$T/scripts
fail() { echo "STOP: $*"; exit 1; }
trap 'rm -f $O/sess61f-journal.txt $O/sess61f-journal.err' EXIT; trap 'exit 1' HUP INT TERM
date '+%Y-%m-%d %H:%M:%S' > $O/sess61f.start
{ printf 'alone old old/adapter-persia-alone\nalone head head/adapter-persia-alone\nws old ws/old/adapter-persia\nws head ws/head/adapter-persia\n'
  s=1; while [ $s -le 48 ]; do printf 's%d old shufu/adapter-persia-old-u%d\ns%d head shufu/adapter-persia-head-u%d\n' $s $s $s $s; s=$((s+1)); done; } > $O/shuf/list-s61u.txt
$S/statx61.sh s61u 2 "m f" $O/shuf/list-s61u.txt head || fail statx61
j=$O/sess61f-journal.txt
journalctl --since "$(cat $O/sess61f.start)" > $j 2> $O/sess61f-journal.err || { cat $O/sess61f-journal.err; rm -f $j $O/sess61f-journal.err; fail "journalctl could not be read"; }
grep -E 'will suspend now|PM: suspend exit' $j > $O/sess61f-suspend.txt; [ $? -le 1 ] || fail "the journal could not be searched"
rm -f $j $O/sess61f-journal.err
[ -s $O/sess61f-suspend.txt ] && fail "the machine suspended during the session"
echo "$(date -Is) SESS61F OK"
