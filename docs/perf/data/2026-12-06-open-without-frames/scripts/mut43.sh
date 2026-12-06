#!/bin/sh
# 15.2.43 mutation check: each mutant replaces one line (checked against its original first), must compile, and must
# make at least one of its tests fail. Files are restored from a copy, never with git checkout.
set -u
R=/home/tomasito/dev/persia; T=/tmp/persia-wave8/t43; O=$T/mut; CG=/tmp/persia-wave8/cg
mkdir -p $O; cd $R || exit 1
fail() { echo "STOP: $*"; exit 1; }
# id | file | line | original | mutant | cargo test args (several runs separated by ;;)
cat > $O/mutants.txt <<'EOF'
m1|crates/persia-engine/src/segment/read/footer.rs|191|    if stored != computed {|    if false && stored != computed {|-p persia-engine --features test-hooks --test segment --test database_replay
m2|crates/persia-format/src/block.rs|465|        check(crc32c(covered), stored_crc, crc_offset)?;|        let _ = (crc32c(covered), stored_crc, crc_offset);|-p persia-format --lib;;-p persia-engine --features test-hooks --test segment --test database_replay
m3|crates/persia-format/src/block.rs|628|        check(crc32c(checked), u32::from_le_bytes(*stored_crc), base)|        check(u32::from_le_bytes(*stored_crc), u32::from_le_bytes(*stored_crc), base)|-p persia-format --lib;;-p persia-engine --features test-hooks --test segment --test database_replay
m4a|crates/persia-engine/src/db/objects.rs|231|        if offset.checked_add(len).is_none_or(|end| end > log_end) {|        if offset.checked_add(len).is_none() {|-p persia-engine --features test-hooks --test database_replay --test database_open --test manifest --test database_crash
m4b|crates/persia-storage/src/container/ranges.rs|116|        header.check_fits(self.end)?;|        let _ = self.end;|-p persia-storage --lib;;-p persia-engine --features test-hooks --test database_replay --test database_open
m5|crates/persia-format/src/frame/stream.rs|247|            Checked::Torn(error) => return Ok(Err(ScanEnd::TornTail { offset: o, error })),|            Checked::Torn(_error) => return Ok(Err(ScanEnd::Clean { offset: o })),|-p persia-format --lib;;-p persia-storage --test container_tail --test container_crash;;-p persia-engine --features test-hooks --test database_crash --test database_open
m6|crates/persia-storage/src/container/ranges.rs|155|        if self.file_locked && !self.file.locks_per_handle() {|        if false {|-p persia-storage --test container_image;;-p persia-engine --features test-hooks --test database_compaction
m7|crates/persia-engine/src/db/merging.rs|390|                if !transient {|                if true {|-p persia-engine --features test-hooks --test database_replay
m8|crates/persia-engine/src/segment/read/footer.rs|82|    let segment = (u64::try_from(tail.len()).ok() == Some(segment_len)).then_some(tail);|    let segment = Some(tail);|-p persia-engine --features test-hooks --test segment --test database_replay
EOF
while IFS='|' read -r id file line orig mutant tests; do
  [ -e "$O/$id.result" ] && continue
  cp "$file" "$O/$id.orig" || fail "copy $file"
  have=$(sed -n "${line}p" "$file")
  [ "$have" = "$orig" ] || { echo "$id: line $line is not the original: $have" | tee "$O/$id.result"; continue; }
  awk -v n="$line" -v t="$mutant" 'NR == n { print t; next } { print }' "$O/$id.orig" > "$file"
  echo "== $id $file:$line" > "$O/$id.log"
  status=survived
  echo "$tests" | tr ';' '\n' | grep -v '^$' | while read -r args; do
    # shellcheck disable=SC2086
    $CG cargo test $args >> "$O/$id.log" 2>&1; echo "exit $? for: $args" >> "$O/$id.log"
  done
  if grep -q "^error\[E\|^error: could not compile" "$O/$id.log"; then status=did-not-compile
  elif grep -q "test result: FAILED\|^exit [1-9][0-9]* for" "$O/$id.log"; then status=killed
  fi
  cp "$O/$id.orig" "$file" || fail "restore $file"
  cmp -s "$O/$id.orig" "$file" || fail "restore check $file"
  failing=$(grep -E "^test .* FAILED$" "$O/$id.log" | head -5 | tr '\n' ' ')
  echo "$id $status: $failing" | tee "$O/$id.result"
done < $O/mutants.txt
find $R/crates -name "*.proptest-regressions" -newer $O/mutants.txt -print > $O/stray-regressions.txt
cd $R && git status --short | grep -v '^?? .zed' > $O/git-status-after.txt
echo MUT DONE
