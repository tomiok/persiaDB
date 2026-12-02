#!/bin/sh
set -u
R=/home/tomasito/dev/persia; T=/tmp/persia-wave8/t34; O=$T/out; CG=/tmp/persia-wave8/cg
cd $R || exit 1
echo "fixup3 start $(date -Is)"
$CG cargo fmt --all; echo "fmt exit $?"
$CG cargo clippy -p persia-engine -p persia-format --all-targets --all-features -- -D warnings > $O/clippy-fixup3.log 2>&1; echo "clippy exit $? $(date -Is)"; grep -E "^(error|warning)" -A 6 $O/clippy-fixup3.log | head -40
$CG cargo test -p persia-engine > $O/test-fixup3.log 2>&1; echo "engine test exit $? $(date -Is) $(grep -c 'test result: ok' $O/test-fixup3.log) ok suites, $(grep -c 'FAILED$' $O/test-fixup3.log) failures"
grep -E "^test .* FAILED$|panicked at" -A 4 $O/test-fixup3.log | head -20
$CG cargo test -p persia-engine --features test-hooks --test search_counters > $O/test-fixup3-counters.log 2>&1; echo "counters test exit $? $(grep -E '^test result' $O/test-fixup3-counters.log | head -1)"
# mutation: the held prefix never held -> the counters test must fail, block_path must still pass (equivalence).
# Restore from a copy, not git: the working tree holds the uncommitted fix-up.
F=crates/persia-engine/src/segment/read/columns.rs; cp $F $T/columns.rs.bak
perl -0pi -e 's/(pub fn held_prefix\(&self, docids: &\[u32\], out: &mut \[u8\]\) -> usize \{\n)/$1        if docids.len() < usize::MAX {\n            return 0;\n        }\n/' $F
echo "mutant applied: $(cmp -s $F $T/columns.rs.bak && echo no || echo yes)"
$CG cargo test -p persia-engine --features test-hooks --test search_counters --test block_path --no-fail-fast > $O/mut-held-never.log 2>&1; echo "mutant held-never: exit $?; failed: $(grep -E '^test .* FAILED$' $O/mut-held-never.log | sed 's/ \.\.\. FAILED//; s/^test //' | tr '\n' ' ')"
grep -E "Running|^test result" $O/mut-held-never.log | paste - - | sed 's/  */ /g' | cut -c1-200
cp $T/columns.rs.bak $F; echo "restored: $(cmp -s $F $T/columns.rs.bak && echo ok || echo FAILED)"
echo "fixup3 done $(date -Is)"
