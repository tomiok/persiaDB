# 15.2.45: medians (min-max) per side, mode and temperature of runs/<label>.jsonl: open, first query, open minor faults.
def med: sort | if length % 2 == 1 then .[length/2|floor] else (.[length/2-1] + .[length/2]) / 2 end;
group_by([.side, .mode, .temp]) | map({
  side: .[0].side, mode: .[0].mode, temp: .[0].temp, n: length,
  resident_before_max: (map(.resident_before) | max),
  open_ms: (map(.r.open_ms) | med), open_min: (map(.r.open_ms) | min), open_max: (map(.r.open_ms) | max),
  first_query_ms: (map(.r.first_query_ms) | med),
  open_minflt: (map(.r.open_minflt) | med), open_majflt: (map(.r.open_majflt) | med),
  query_minflt: (map(.r.query_minflt) | med)
}) | .[] | "\(.side)\t\(.mode)\t\(.temp)\tn=\(.n)\tres_before_max=\(.resident_before_max)\topen=\(.open_ms) (\(.open_min)-\(.open_max))\tq1=\(.first_query_ms)\tminflt=\(.open_minflt)\tmajflt=\(.open_majflt)\tq_minflt=\(.query_minflt)"
