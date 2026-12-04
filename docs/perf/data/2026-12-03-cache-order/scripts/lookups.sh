#!/bin/sh
# 15.2.39: per head-instrumented profile run, each lookup's order work (whole process, warm-up included): lookups,
# mean and longest ns, most slots touched, and the ns histogram (<=100, <=250, <=1000, <=10000, more). -> CSV
O=/tmp/persia-wave8/t39/out/prof
echo "run,lookups,mean_ns,max_ns,max_slots,le100,le250,le1000,le10000,more"
for p in $O/$1-*instrhead*.passes; do n=${p##*/}; n=${n%.passes}
  awk -F, -v n=$n '$1=="lookups"{printf "%s,%d,%.1f,%d,%d,%d,%d,%d,%d,%d\n", n, $2, $3/$2, $4, $5, $6, $7, $8, $9, $10}' $p
done
