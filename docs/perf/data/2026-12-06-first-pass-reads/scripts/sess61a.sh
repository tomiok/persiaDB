#!/bin/sh
# 15.2.56, cycles by line: the timed session, one command under one sleep inhibitor, every binary built before it
# (build61.sh, shuf61.sh). In order:
#   1. stat61.sh s61a 10        the counters on the four kinds of aligned binary, ten rounds, old head head old
#   2. rec61.sh 3               the cycles records (and the call-graph records of the frame-pointer kinds)
#   3. rec61.sh 3 ... dec       records of the µops the decoder dispatched, one sample every 200 003
#   4. statx61.sh s61x 4 "m f"  the relinks (the same object code at other addresses) and the as-built adapters
#   5. sorted49.sh              the leaf's own protocol on the two pairs of aligned drivers, 20 rounds a mode:
#                               t61t (aligned) and t61u (aligned with frame pointers)
# Three drivers are copied under the names sorted49.sh reads (first_pass-ahead6, -fbase6 and -fhead6 in the
# scratch bin directory); first_pass-abase, there since §9.2, is compared with old's aligned driver first. (The
# three copies were compared with the session's binaries after it, by hand: the same bytes.) A suspend during the
# session stops it at the end.
# Usage: systemd-inhibit --what=idle:sleep sess61a.sh
# Corrected after its runs, from the review of #173 (2026-12-08): the suspend check stops when journalctl fails
# (it read a failure as no suspend); the three driver copies are checked with cmp. The committed outputs are
# unchanged.
# Corrected again, from the second review of #173 (2026-12-09): the journal's temp files
# are removed on every exit, by a trap (a failed search of the journal left them). The committed outputs are
# unchanged.
set -u
T=/tmp/persia-wave8/t49; O=$T/final61; S=$T/scripts
fail() { echo "STOP: $*"; exit 1; }
trap 'rm -f $O/sess61a-journal.tmp $O/sess61a-journal.err' EXIT; trap 'exit 1' HUP INT TERM
date '+%Y-%m-%d %H:%M:%S' > $O/sess61a.start
cmp -s $T/bin/first_pass-abase $O/bin/old/first_pass-aligned || fail "first_pass-abase is not old's aligned driver"
cp $O/bin/head/first_pass-aligned $T/bin/first_pass-ahead6 && cmp -s $O/bin/head/first_pass-aligned $T/bin/first_pass-ahead6 || fail "copy ahead6"
cp $O/bin/old/first_pass-afp $T/bin/first_pass-fbase6 && cmp -s $O/bin/old/first_pass-afp $T/bin/first_pass-fbase6 || fail "copy fbase6"
cp $O/bin/head/first_pass-afp $T/bin/first_pass-fhead6 && cmp -s $O/bin/head/first_pass-afp $T/bin/first_pass-fhead6 || fail "copy fhead6"
$S/stat61.sh s61a 10 || fail stat61
$S/rec61.sh 3 || fail rec61
$S/rec61.sh 3 "aa af da df" de_dis_uops_from_decoder.decoder_dispatched:u 200003 dec || fail "rec61 dec"
$S/statx61.sh s61x 4 "m f" $O/shuf/list-s61x.txt || fail statx61
$S/sorted49.sh t61t 20 abase ahead6 || fail "sorted49 t61t"
$S/sorted49.sh t61u 20 fbase6 fhead6 || fail "sorted49 t61u"
journalctl --since "$(cat $O/sess61a.start)" > $O/sess61a-journal.tmp 2> $O/sess61a-journal.err || { cat $O/sess61a-journal.err; rm -f $O/sess61a-journal.tmp $O/sess61a-journal.err; fail "journalctl could not be read"; }
grep -E 'will suspend now|PM: suspend exit' $O/sess61a-journal.tmp > $O/sess61a-suspend.txt; [ $? -le 1 ] || fail "the journal could not be searched"
rm -f $O/sess61a-journal.tmp $O/sess61a-journal.err
[ -s $O/sess61a-suspend.txt ] && fail "the machine suspended during the session"
echo "$(date -Is) SESS61A OK"
