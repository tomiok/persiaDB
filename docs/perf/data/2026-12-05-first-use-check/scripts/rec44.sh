#!/bin/sh
# 15.2.44: a frame-pointer record of segment_open/large_dict_first_use (criterion --profile-time). Usage: rec44.sh <tag> <bench binary>
set -u
W=/tmp/persia-wave8/w10; O=$W/perf; T=$1; BIN=$2
[ -e $O/$T.data ] && { echo "STOP: $O/$T.data exists"; exit 1; }
$W/state.sh "before rec $T"
perf record -e cycles -F 4000 --call-graph fp -o $O/$T.data -- $BIN --bench 'segment_open/large_dict_first_use' --profile-time 15 > $O/$T.bench.log 2> $O/$T.record.err || { echo "STOP: record $?"; exit 1; }
$W/state.sh "after rec $T"
$W/incl.sh $O/$T.data > $O/$T.incl.txt
echo "REC OK $T"
