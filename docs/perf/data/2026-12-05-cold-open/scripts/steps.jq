# Median per step over the selected runs: input = array of run records.
def median: sort | if length % 2 == 1 then .[length/2|floor] else (.[length/2-1] + .[length/2]) / 2 end;
map(.r.steps) as $all
| ($all[0] | map(.[0])) as $names
| [ $names[] as $n | {step: $n, median_ms: ([ $all[] | map(select(.[0]==$n))[0][1] ] | median), count: ($all[0] | map(select(.[0]==$n))[0][2])} ]
