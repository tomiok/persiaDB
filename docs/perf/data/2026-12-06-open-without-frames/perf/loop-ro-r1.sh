#!/bin/sh
for i in 1 2 3 4 5 6 7 8 9 10; do
  /tmp/persia-wave8/t43/bin/pcache evict /tmp/persia-wave8/t43/idx/bench.persia > /dev/null || exit 3
  r=$(/tmp/persia-wave8/t43/bin/pcache resident /tmp/persia-wave8/t43/idx/bench.persia)
  echo "$r" >> /tmp/persia-wave8/t43/perf/cold-ro-r1.resident
  case "$r" in *resident_pages=0/*) ;; *) echo "not evicted: $r"; exit 4;; esac
  /tmp/persia-wave8/t43/bin/cold_open-fp /tmp/persia-wave8/t43/idx/bench.persia --read-only --query dimensions >> /tmp/persia-wave8/t43/perf/cold-ro-r1.jsonl || exit 5
done
