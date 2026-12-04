#!/bin/sh
# 15.2.39: per profile run, the latency (p50, p99, p99.9, max) and, for an instrumented run, its compaction passes in
# the timed passes only (touch index past the warm-up's hits + 2 misses): count, passes per timed query, items walked
# (longest, mean), duration (longest, mean, total), and the total per lookup. Usage: passes.sh <phase>  -> CSV
O=/tmp/persia-wave8/t39/out/prof
echo "run,p50_ms,p99_ms,p999_ms,max_ms,queries,lookups_timed,passes,queries_per_pass,items_max,items_mean,us_max,us_mean,ns_per_lookup"
for j in $O/$1-*.json; do
  n=${j%.json}; name=${n##*/}
  lat=$(awk -F': ' '/"p50_ms"/{a=$2}/"p99_ms"/{b=$2}/"p999_ms"/{c=$2}/"max_ms"/{d=$2}/"count"/{e=$2} END{gsub(/,/,"",a);gsub(/,/,"",b);gsub(/,/,"",c);gsub(/,/,"",d);gsub(/,/,"",e);print a","b","c","d","e}' $j)
  w=$(awk '/counters_after_warmup/{f=1} f&&/"block_cache.hits"/{gsub(/[^0-9]/,"");h=$0} f&&/"block_cache.misses"/{gsub(/[^0-9]/,"");m=$0; print h+2*m; exit}' $j)
  e=$(awk '/counters_after_timed/{f=1} f&&/"block_cache.hits"/{gsub(/[^0-9]/,"");h=$0} f&&/"block_cache.misses"/{gsub(/[^0-9]/,"");m=$0; print h+2*m; exit}' $j)
  q=$(echo $lat | cut -d, -f5)
  if [ -s $n.passes ]; then
    awk -F, -v w=$w -v e=$e -v q=$q -v lat=$lat -v name=$name '
      $1=="pass" && $2>w { k++; it+=$3; if($3>im)im=$3; ns+=$5; if($5>nm)nm=$5 }
      $1=="end" { if ($2 != e) bad=1 }
      END { printf "%s,%s,%d,%d,%s,%d,%.0f,%.1f,%.1f,%.2f%s\n", name, lat, e-w, k, (k?sprintf("%.1f",q/k):"inf"), im, (k?it/k:0), nm/1000, (k?ns/k/1000:0), (e>w?ns/(e-w):0), (bad?",TOUCHES-MISMATCH":"") }' $n.passes
  else
    echo "$name,$lat,$((e-w)),,,,,,,"
  fi
done | sed 's/,200,/,/' 
