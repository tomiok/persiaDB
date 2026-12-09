#!/bin/sh
# 15.2.56, cycles by line: the fourth timed session, under one sleep inhibitor, asked for by the second review of
# the text: the 5 % itself beside the relinks, with the decoder's counters. `main` before #172 (7c24d48) against
# old (196c6b1) on the builds that were measured before the relinks: the adapters as the harness ran them in
# §9.10 (built with the compare workspace, final58/bin/{old,main}/adapter-persia; tag ws) and the unshuffled
# aligned adapters (§9.10's; tag s0), both checked by SHA-256 against §9.10's sums; the ws adapters are copied
# here, the s0 ones compared with the copies build61.sh and shuf61m.sh made. The counters of
# groups m and f, ten rounds (statx61.sh s61w; old then main in odd rounds, main then old in even ones).
# Usage: systemd-inhibit --what=idle:sleep sess61d.sh
# Corrected after its runs, from the review of #173 (2026-12-08): the suspend check stops when journalctl fails
# (it read a failure as no suspend); the s0 aligned adapters are compared with §9.10's again after the run. The
# committed outputs are unchanged.
# Corrected again, from the second review of #173 (2026-12-09): the journal's temp files
# are removed on every exit, by a trap (a failed search of the journal left them). The committed outputs are
# unchanged.
set -u
T=/tmp/persia-wave8/t49; O=$T/final61; S=$T/scripts
fail() { echo "STOP: $*"; exit 1; }
trap 'rm -f $O/sess61d-journal.tmp $O/sess61d-journal.err' EXIT; trap 'exit 1' HUP INT TERM
date '+%Y-%m-%d %H:%M:%S' > $O/sess61d.start
(cd $T/final58/bin && grep -E ' (old|main)/adapter-persia(-aligned)?$' $T/final58/SHA256SUMS | sha256sum -c --quiet) || fail "§9.10's adapters changed"
mkdir -p $O/bin/ws/old $O/bin/ws/main
for s in old main; do cp $T/final58/bin/$s/adapter-persia $O/bin/ws/$s/adapter-persia && cmp -s $T/final58/bin/$s/adapter-persia $O/bin/ws/$s/adapter-persia || fail "copy $s"; done
cmp -s $T/final58/bin/old/adapter-persia-aligned $O/bin/old/adapter-persia-aligned || fail "old's aligned adapter is not §9.10's"
cmp -s $T/final58/bin/main/adapter-persia-aligned $O/bin/main/adapter-persia-aligned || fail "main's aligned adapter is not §9.10's"
(cd $O/bin && sha256sum ws/old/adapter-persia ws/main/adapter-persia) > $O/SHA256SUMS-ws || fail sums
printf 's0 old old/adapter-persia-aligned\ns0 main main/adapter-persia-aligned\nws old ws/old/adapter-persia\nws main ws/main/adapter-persia\n' > $O/shuf/list-s61w.txt
$S/statx61.sh s61w 10 "m f" $O/shuf/list-s61w.txt main || fail statx61
(cd $O/bin && sha256sum -c --quiet $O/SHA256SUMS-ws) || fail "the workspace adapters changed"
for s in old main; do cmp -s $T/final58/bin/$s/adapter-persia-aligned $O/bin/$s/adapter-persia-aligned || fail "$s's aligned adapter changed during the session"; done
journalctl --since "$(cat $O/sess61d.start)" > $O/sess61d-journal.tmp 2> $O/sess61d-journal.err || { cat $O/sess61d-journal.err; rm -f $O/sess61d-journal.tmp $O/sess61d-journal.err; fail "journalctl could not be read"; }
grep -E 'will suspend now|PM: suspend exit' $O/sess61d-journal.tmp > $O/sess61d-suspend.txt; [ $? -le 1 ] || fail "the journal could not be searched"
rm -f $O/sess61d-journal.tmp $O/sess61d-journal.err
[ -s $O/sess61d-suspend.txt ] && fail "the machine suspended during the session"
echo "$(date -Is) SESS61D OK"
