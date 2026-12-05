# t12: the open's steps (disjoint), median of each over the instr runs of $mode/$temp, their sum, and the measured open
# (median of the head runs, the uninstrumented binary, same session, alternating). Input: the run records (slurped).
def median: sort | if length % 2 == 1 then .[length/2|floor] else (.[length/2-1] + .[length/2]) / 2 end;
def step($r; $n): ($r.r.steps | map(select(.[0]==$n)) | if length == 0 then 0 else .[0][1] end);
def steps($r; $ns): [ $ns[] as $n | step($r; $n) ] | add;
def groups:
  if $mode == "rw" then [
    ["facade before the engine (stat, cache, parents, exists, options)", ["F1 stat+new_block_cache","F2w.a check_parents","F2w.b exists","F2w.c database_options"]],
    ["container open: path, file, lock", ["C1 canonicalize+lock_beside","C2 vfs.open+take_lock+same_file"]],
    ["superblock: 12 KiB prefix, header and slot CRCs, bounds", ["C3a prefix stat+read_at 12 KiB","C3b header+slots+bounds"]],
    ["manifest: container check, committed frames, engine read + decode", ["C3c check_manifest","C3d committed_frames","L1 read_manifest"]],
    ["tail scan from log_end + fdatasync", ["C3e recover_tail (incl. sync)"]],
    ["collections: registry, schema, memtables, objects, Collection::new", ["R0 with_builtins+cache","L2 schema clone+check_analyzers+memtable","L3 ContainerObjects::new","L5 Collection::new"]],
    ["segment frames: read whole + frame CRC (x6)", ["S1 objects.get_range (frame read+CRC)"]],
    ["segment open: footer, tables, sections, FSTs (x6)", ["S2 open_source (Segment::open_with_cache + id checks)"]],
    ["WAL resume, pre-scan, replay, retire, assemble", ["R2 WalWriter::resume","R3 assemble","R4 refuse_pending_skipped+replay+retire+rest"]],
    ["blob pack open (lock, sweep)", ["D2 pack_beside+with_pack (PackStore::open_writer)"]],
    ["facade after the engine (handle, maintenance thread)", ["F2w.e read_write","F3 quarantined_by+Inner","F4 Thread::start"]]
  ] else [
    ["facade before the engine (stat, cache, parents, exists)", ["F1 stat+new_block_cache","F2r.a check_parents+exists"]],
    ["reader lease (2 container opens: superblock + manifest checks)", ["DR1 ReaderLease::take_beside"]],
    ["container open: superblock, manifest check, committed frames", ["ER1 Container::open (ro)"]],
    ["map + registry", ["ER2a map_reads","ER2b registry with_builtins"]],
    ["manifest: engine read + decode", ["L1 read_manifest"]],
    ["collections: schema, memtables, objects, Collection::new", ["L2 schema clone+check_analyzers+memtable","L3 ContainerObjects::new","L5 Collection::new"]],
    ["segment frames: mapped slice + frame CRC (page faults) (x6)", ["S1 objects.get_range (frame read+CRC)"]],
    ["segment open: footer, tables, sections, FSTs (x6)", ["S2 open_source (Segment::open_with_cache + id checks)"]],
    ["WAL chunks + replay, snapshot", ["ER2c.2 wal_chunks+replay","ER2c.3 snapshot_of+state"]],
    ["blob pack open + lease set_open", ["DR3 pack_beside+leased (pack open, lease set_open)"]],
    ["facade after the engine (handle)", ["F3 quarantined_by+Inner","F4 Thread::start"]]
  ] end;
[ .[] | select(.side=="instr" and .mode==$mode and .temp==$temp) ] as $runs
| [ .[] | select(.side=="head" and .mode==$mode and .temp==$temp) | .r.open_ms ] as $head
| groups as $g
| [ $g[] as [$name, $ns] | {step: $name, median_ms: ([ $runs[] as $r | steps($r; $ns) ] | median)} ] as $rows
| {mode: $mode, temp: $temp, runs: ($runs|length), rows: $rows,
   sum_of_step_medians_ms: ([ $rows[].median_ms ] | add),
   median_of_per_run_sums_ms: ([ $runs[] as $r | [ $g[] as [$n, $ns] | steps($r; $ns) ] | add ] | median),
   instr_open_ms_median: ([ $runs[].r.open_ms ] | median),
   head_open_ms_median: ($head | median), head_runs: ($head|length)}
| . + {sum_vs_head_pct: (100 * (.sum_of_step_medians_ms - .head_open_ms_median) / .head_open_ms_median)}
