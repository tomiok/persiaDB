#!/bin/sh
# 15.2.34 mutation sanity checks of steps a, b, c (CLAUDE.md Workflow): break the code on purpose, run the targeted
# tests, restore the exact bytes with git checkout. One cargo job at a time through the wrapper.
set -u
R=/home/tomasito/dev/persia; O=/tmp/persia-wave8/t34/out; CG=/tmp/persia-wave8/cg
cd $R || exit 1
echo "mutate start $(date -Is) $(git rev-parse --short HEAD); dirty: $(git status --porcelain crates | wc -l)"
run() { # name
  $CG cargo test -p persia-engine --lib --test block_path --test search_counters --test segment > $O/mut-$1.log 2>&1
  code=$?
  echo "$1: changed $(git status --porcelain crates | wc -l) file(s); exit $code; failed: $(grep -E '^test .* FAILED$' $O/mut-$1.log | sed 's/ \.\.\. FAILED//; s/^test //' | tr '\n' ' ')"
  git checkout -- crates/persia-engine
  [ "$(git status --porcelain crates | wc -l)" = 0 ] || echo "RESTORE FAILED after $1"
}
# M1 (a): the pre-check never refuses
sed -i 's/threshold.is_some_and(|t| score < t)/{ let _ = (threshold, score); false }/' crates/persia-engine/src/search/top_k.rs; run m1-no-precheck
# M2 (b): the slice min_norm check removed
perl -0pi -e 's/&& min_norm\.is_none_or\(\|m\| norms\.iter\(\)\.all\(\|&norm\| norm >= m\)\)/&& { let _ = min_norm; true }/' crates/persia-engine/src/search/word.rs; run m2-no-min-norm-check
# M3 (c): the run's norms misaligned by one against its frequencies
sed -i 's/for ((score, \&tf), \&norm) in out.iter_mut().zip(tfs).zip(norms) {/for ((score, \&tf), \&norm) in out.iter_mut().zip(tfs).zip(norms.iter().skip(1)) {/' crates/persia-engine/src/score.rs; run m3-norms-misaligned
# M4 (c): the pass never stops at the bound
sed -i 's/        self.prunes \&\& raise(\&mut self.raised, t) \&\& self.bound <= t$/        { let _ = (self.prunes, raise(\&mut self.raised, t), self.bound <= t); false }/' crates/persia-engine/src/search/word.rs; run m4-no-stop
# M5 (c): a document below the threshold not counted as scored
perl -0pi -e 's/        bump\(Counter::DocsScored\);\n        self\.last = doc;/        self.last = doc;/; s/        let Some\(t\) = \(self\.offer\)\(doc, score\) else \{/        bump(Counter::DocsScored);\n        let Some(t) = (self.offer)(doc, score) else {/' crates/persia-engine/src/search/word.rs; run m5-uncounted
# M6 (b): the gathered norm is the next document's
sed -i 's/let Some(\&norm) = in_block(docid).and_then(|i| block.get(i)) else {/let Some(\&norm) = in_block(docid).and_then(|i| block.get(i.wrapping_add(1))) else {/' crates/persia-engine/src/segment/read/columns.rs; run m6-wrong-norm
echo "mutate done $(date -Is); dirty: $(git status --porcelain crates | wc -l)"
