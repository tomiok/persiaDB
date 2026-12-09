#!/bin/sh
# 15.2.56, cycles by line, the maintainer's step E (a): the head (4f00e71) against `main` before #172 (7c24d48) in
# one session, the first side `main`, so that a difference is the head over `main`. Three runs of statx61.sh:
#   s61t  ten rounds: the adapters as the harness runs them (tag ws), the unshuffled aligned adapters (tag s0) and
#         the adapters built alone as built (tag alone)
#   s61s  two rounds: the 48 aligned relinks of each (shuf61.sh's of the head, shuf61m.sh's of `main`)
#   s61r  two rounds: the 48 unaligned relinks of each (shuf61u.sh's)
# Groups m and f; `main` then the head in odd rounds, the head then `main` in even ones. Run under one sleep
# inhibitor together with sess61f.sh.
# Usage: systemd-inhibit --what=idle:sleep sess61g.sh
# Corrected after its runs, from the second review of #173 (2026-12-09): the journal's temp files
# are removed on every exit, by a trap (a failed search of the journal left them). The committed outputs are
# unchanged.
set -u
T=/tmp/persia-wave8/t49; O=$T/final61; S=$T/scripts
fail() { echo "STOP: $*"; exit 1; }
trap 'rm -f $O/sess61g-journal.txt $O/sess61g-journal.err' EXIT; trap 'exit 1' HUP INT TERM
date '+%Y-%m-%d %H:%M:%S' > $O/sess61g.start
printf 'ws main ws/main/adapter-persia\nws head ws/head/adapter-persia\ns0 main main/adapter-persia-aligned\ns0 head head/adapter-persia-aligned\nalone main main/adapter-persia-alone\nalone head head/adapter-persia-alone\n' > $O/shuf/list-s61t.txt
{ s=1; while [ $s -le 48 ]; do printf 's%d main shuf-main/adapter-persia-main-s%d\ns%d head shuf/adapter-persia-head-s%d\n' $s $s $s $s; s=$((s+1)); done; } > $O/shuf/list-s61s.txt
{ s=1; while [ $s -le 48 ]; do printf 's%d main shufu/adapter-persia-main-u%d\ns%d head shufu/adapter-persia-head-u%d\n' $s $s $s $s; s=$((s+1)); done; } > $O/shuf/list-s61r.txt
$S/statx61.sh s61t 10 "m f" $O/shuf/list-s61t.txt head main || fail "statx61 s61t"
$S/statx61.sh s61s 2 "m f" $O/shuf/list-s61s.txt head main || fail "statx61 s61s"
$S/statx61.sh s61r 2 "m f" $O/shuf/list-s61r.txt head main || fail "statx61 s61r"
j=$O/sess61g-journal.txt
journalctl --since "$(cat $O/sess61g.start)" > $j 2> $O/sess61g-journal.err || { cat $O/sess61g-journal.err; rm -f $j $O/sess61g-journal.err; fail "journalctl could not be read"; }
grep -E 'will suspend now|PM: suspend exit' $j > $O/sess61g-suspend.txt; [ $? -le 1 ] || fail "the journal could not be searched"
rm -f $j $O/sess61g-journal.err
[ -s $O/sess61g-suspend.txt ] && fail "the machine suspended during the session"
echo "$(date -Is) SESS61G OK"
