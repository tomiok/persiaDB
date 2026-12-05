#!/bin/sh
for i in 1 2 3 4 5 6 7 8 9 10; do
  /tmp/persia-wave8/t12/pcache/pcache evict /tmp/persia-wave8/t12/idx/bench.persia > /dev/null || exit 3
  r=$(/tmp/persia-wave8/t12/pcache/pcache resident /tmp/persia-wave8/t12/idx/bench.persia)
  echo "$r" >> /tmp/persia-wave8/t12/out/perf/cold-ro-r2.resident
  case "$r" in *resident_pages=0/*) ;; *) echo "not evicted: $r"; exit 4;; esac
  /tmp/persia-wave8/t12/bin/cold_open-fp-head /tmp/persia-wave8/t12/idx/bench.persia --read-only --query dimensions >> /tmp/persia-wave8/t12/out/perf/cold-ro-r2.jsonl || exit 5
done
