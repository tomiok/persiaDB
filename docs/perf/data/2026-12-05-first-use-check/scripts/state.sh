#!/bin/sh
# Read back the profiling state (never changes it). Usage: state.sh <label>
echo "$(date -Is) $1 gov=$(cat /sys/devices/system/cpu/cpu*/cpufreq/scaling_governor|sort -u|tr '\n' ' ')paranoid=$(cat /proc/sys/kernel/perf_event_paranoid) kptr=$(cat /proc/sys/kernel/kptr_restrict)" | tee -a /tmp/persia-wave8/w10/state.log
