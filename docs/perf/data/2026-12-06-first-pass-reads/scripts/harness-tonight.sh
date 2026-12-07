#!/bin/bash
# ROADMAP 15.2.56: the eligible comparison runs of the change that moves the per-thread count out of the block
# cache (00785fa5), two per side, alternating head, base, head, base, taken while the machine is idle.
#
# Each run waits until the desktop session has been idle (logind's IdleHint, set after 15 minutes without input) and
# no cargo or rustc is running, then runs under `systemd-inhibit --what=idle:sleep`, so the machine does not suspend
# during it (it suspends after 2 hours idle; a run takes about 10 minutes). A run that stops as disturbed is tried
# again, up to 6 times. Binaries are the ones measured on 2026-12-07, checked by SHA-256. The profiling state is read
# back before and after every run and logged; a state other than performance / 1 / 1 stops the script.
# Nothing else is started, built or edited. Log: $D/tonight/harness-tonight.log
set -u
D=/home/tomasito/dev/persia-wt/t57-data; B=$D/bin; O=$D/tonight; LOG=$O/harness-tonight.log
P=/home/tomasito/dev/persia-wt/perf-batch1/benches/compare
HEADWT=/home/tomasito/dev/persia-wt/t49-head; BASEWT=/home/tomasito/dev/persia-wt/t49-base
say() { echo "$(date -Is) $*" >> $LOG; }
fail() { say "STOP: $*"; exit 1; }
(cd $B && sha256sum -c --quiet SHA256SUMS) >> $LOG 2>&1 || fail "binaries changed"
[ "$(git -C $HEADWT rev-parse --short=7 HEAD)" = 00785fa ] || fail "head worktree is not at 00785fa"
[ "$(git -C $BASEWT rev-parse --short=7 HEAD)" = 196c6b1 ] || fail "base worktree is not at 196c6b1"
state() {
  g=$(cat /sys/devices/system/cpu/cpu*/cpufreq/scaling_governor | sort -u | tr '\n' ' ')
  s="$(date -Is),${g% },$(cat /proc/sys/kernel/perf_event_paranoid),$(cat /proc/sys/kernel/kptr_restrict),$1 load1=$(cut -d' ' -f1 /proc/loadavg)"
  echo "$s" >> $O/profiling-state-tonight.csv
  case $s in *,performance,1,1,*) ;; *) fail "profiling state: $s";; esac
}
idle() { # the active graphical session reports idle, and nothing builds
  sid=$(loginctl list-sessions --no-legend | awk '$3=="tomasito" && $4=="seat0" {print $1; exit}')
  [ "$(loginctl show-session "$sid" -p IdleHint --value 2>/dev/null)" = yes ] || return 1
  [ "$(pgrep -x 'cargo|rustc|rust-analyzer|clippy-driver' | wc -l)" = 0 ] || return 1
  awk '{exit !($1 < 1.0)}' /proc/loadavg
}
run() { # side n
  side=$1; n=$2; RES=$P/results-15.2.56-night-$side-$n
  [ -n "$(ls $RES/*.json 2>/dev/null)" ] && { say "$side $n already done"; return 0; }
  wt=$HEADWT; [ $side = base ] && wt=$BASEWT
  try=0
  while [ $try -lt 6 ]; do
    try=$((try+1))
    until idle; do sleep 60; done
    rm -rf $RES; mkdir -p $RES
    state "before night $side $n try $try"
    say "start $side $n try $try"
    (cd $wt/benches/compare && systemd-inhibit --what=idle:sleep --why="persia comparison run (ROADMAP 15.2.56)" \
      $B/$side/compare run --tier 200k --engines persia,tantivy --data $P/data/msmarco --work $P/data/work \
      --results $RES --quiet-wait 1800 --persia-cli $B/$side/persia) > $O/night-$side-$n-try$try.log 2>&1
    rc=$?
    state "after night $side $n try $try"
    say "end $side $n try $try exit $rc $(ls $RES/*.json 2>/dev/null | sed 's#.*/##')"
    [ $rc = 0 ] && [ -n "$(ls $RES/*.json 2>/dev/null)" ] && return 0
  done
  fail "$side $n: 6 tries"
}
say "waiting for an idle machine"
run head 1; run base 1; run head 2; run base 2
(cd $P && sha256sum results-15.2.56-night-*/*.json) > $O/results-night.sha256
say "DONE"
