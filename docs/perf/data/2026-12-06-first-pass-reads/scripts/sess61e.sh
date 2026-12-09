#!/bin/sh
# 15.2.56, cycles by line: the fifth timed session, under one sleep inhibitor, asked for by the third review of the
# text: do builds in the linker's order sit inside their own shuffled population? Old (196c6b1) against `main`
# before #172 (7c24d48), on the adapters built for their package alone as built (no alignment; tag alone), on 48
# relinks of each of those with the sections shuffled (shuf61u.sh; tags s1 to s48), and on the adapters as the
# harness ran them in §9.10 (built with the compare workspace; tag ws). The counters of groups m and f, two rounds
# (statx61.sh s61v; old then main in the first, main then old in the second).
# Usage: systemd-inhibit --what=idle:sleep sess61e.sh
# Corrected after its runs, from the review of #173 (2026-12-08): the suspend check stops when journalctl fails
# (it read a failure as no suspend). The committed outputs are unchanged.
# Corrected again, from the second review of #173 (2026-12-09): the journal's temp files
# are removed on every exit, by a trap (a failed search of the journal left them). The committed outputs are
# unchanged.
set -u
T=/tmp/persia-wave8/t49; O=$T/final61; S=$T/scripts
fail() { echo "STOP: $*"; exit 1; }
trap 'rm -f $O/sess61e-journal.tmp $O/sess61e-journal.err' EXIT; trap 'exit 1' HUP INT TERM
date '+%Y-%m-%d %H:%M:%S' > $O/sess61e.start
{ printf 'alone old old/adapter-persia-alone\nalone main main/adapter-persia-alone\nws old ws/old/adapter-persia\nws main ws/main/adapter-persia\n'
  s=1; while [ $s -le 48 ]; do printf 's%d old shufu/adapter-persia-old-u%d\ns%d main shufu/adapter-persia-main-u%d\n' $s $s $s $s; s=$((s+1)); done; } > $O/shuf/list-s61v.txt
$S/statx61.sh s61v 2 "m f" $O/shuf/list-s61v.txt main || fail statx61
journalctl --since "$(cat $O/sess61e.start)" > $O/sess61e-journal.tmp 2> $O/sess61e-journal.err || { cat $O/sess61e-journal.err; rm -f $O/sess61e-journal.tmp $O/sess61e-journal.err; fail "journalctl could not be read"; }
grep -E 'will suspend now|PM: suspend exit' $O/sess61e-journal.tmp > $O/sess61e-suspend.txt; [ $? -le 1 ] || fail "the journal could not be searched"
rm -f $O/sess61e-journal.tmp $O/sess61e-journal.err
[ -s $O/sess61e-suspend.txt ] && fail "the machine suspended during the session"
echo "$(date -Is) SESS61E OK"
