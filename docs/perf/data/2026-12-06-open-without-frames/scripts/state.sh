#!/bin/sh
# Read back the profiling state (never changes it). Usage: state.sh <label>
echo "$(date -Is) $1 gov=$(cat /sys/devices/system/cpu/cpu*/cpufreq/scaling_governor|sort | uniq -c | tr -s ' ' | tr '\n' ' ')paranoid=$(cat /proc/sys/kernel/perf_event_paranoid) kptr=$(cat /proc/sys/kernel/kptr_restrict) load1=$(cut -d' ' -f1 /proc/loadavg)" | tee -a /tmp/persia-wave8/t43/state.log
