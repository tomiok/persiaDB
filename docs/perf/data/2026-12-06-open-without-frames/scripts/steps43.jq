# 15.2.43: per-step medians (ms, and call count) of the instrumented side's opens: steps43.jq --arg side instr-rw --arg temp cold
def med: sort | if length == 0 then null else (if length % 2 == 1 then .[length/2|floor] else (.[length/2-1] + .[length/2]) / 2 end) end;
map(select(.side == $side and .temp == $temp)) as $runs
| ($runs | length) as $n
| [$runs[] | .r.steps[] | {name: .[0], ms: .[1], calls: .[2]}] | group_by(.name)
| map({name: .[0].name, ms: (map(.ms) | . + [range(0; $n - length) | 0] | med), calls: (map(.calls) | med), n: length})
| sort_by(.name) | .[] | "\(.name)\t\(.ms)\t\(.calls)\t\(.n)"
