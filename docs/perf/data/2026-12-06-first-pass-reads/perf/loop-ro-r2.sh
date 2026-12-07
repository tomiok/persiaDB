#!/bin/sh
for i in 1 2 3 4 5 6 7 8 9 10; do
  /tmp/persia-wave8/t49/bin/pcache evict /tmp/persia-wave8/t49/idx/bench.persia > /dev/null || exit 3
  r=$(/tmp/persia-wave8/t49/bin/pcache resident /tmp/persia-wave8/t49/idx/bench.persia)
  echo "$r" >> /tmp/persia-wave8/t49/perf/cold-ro-r2.resident
  case "$r" in *resident_pages=0/*) ;; *) echo "not evicted: $r"; exit 4;; esac
  /tmp/persia-wave8/t49/bin/first_pass-fp-base /tmp/persia-wave8/t49/idx/bench.persia --read-only --pass --kinds term,and,phrase > /tmp/persia-wave8/t49/perf/cold-ro-r2.$i.jsonl || exit 5
done
