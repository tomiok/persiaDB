# 15.2.43: medians (min-max) by side and temperature from a run-cold43.sh file.
def med: sort | if length == 0 then null else (if length % 2 == 1 then .[length/2|floor] else (.[length/2-1] + .[length/2]) / 2 end) end;
group_by(.side + " " + .temp) | map({
  side: .[0].side, temp: .[0].temp, n: length,
  open_ms: (map(.r.open_ms) | med), open_min: (map(.r.open_ms) | min), open_max: (map(.r.open_ms) | max),
  first_query_ms: (map(.r.first_query_ms // null) | map(select(. != null)) | med),
  minflt: (map(.r.open_minflt // .r.minflt) | med), majflt: (map(.r.open_majflt // .r.majflt) | med),
  disk_reads: (map((.r.open_disk // .r.disk)[0]) | med), disk_merged: (map((.r.open_disk // .r.disk)[1]) | med),
  disk_kib: (map((.r.open_disk // .r.disk)[2] / 2) | med), disk_ms: (map((.r.open_disk // .r.disk)[3]) | med),
  kib_per_req: (map((.r.open_disk // .r.disk) | if .[0] > 0 then .[2] / 2 / .[0] else null end) | map(select(. != null)) | med),
  q_disk_reads: (map(.r.query_disk[0] // null) | map(select(. != null)) | med)
})
