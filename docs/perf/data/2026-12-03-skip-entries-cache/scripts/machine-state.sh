#!/bin/sh
# Read back (never change) the profiling state, with the time of the read: governor per CPU, perf_event_paranoid, kptr_restrict, load, temps.
printf '%s | governor: %s | perf_event_paranoid %s | kptr_restrict %s | load %s | %s | %s\n' \
  "$(date -Is)" \
  "$(cat /sys/devices/system/cpu/cpu*/cpufreq/scaling_governor | sort | uniq -c | tr -s ' ' | tr '\n' ';')" \
  "$(cat /proc/sys/kernel/perf_event_paranoid)" \
  "$(cat /proc/sys/kernel/kptr_restrict)" \
  "$(cut -d' ' -f1-3 /proc/loadavg)" \
  "$(sensors 2>/dev/null | grep -E 'Tctl|Tccd1' | tr -s ' ' | tr '\n' ' ')" \
  "${1:-}" | tee -a /tmp/persia-wave8/t38/out/machine-state.log
