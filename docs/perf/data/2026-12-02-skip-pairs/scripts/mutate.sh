#!/bin/bash
# 15.2.33 mutation sanity: each mutant is applied to one src file, the named tests run, the file restored byte for byte.
set -u
R=/home/tomasito/dev/persia; O=/tmp/persia-wave8/t33/out/mutations; CG=/tmp/persia-wave8/cg
cd $R || exit 1
run() { # name file perl-expr cargo-test-args...
  local name=$1 file=$2 expr=$3; shift 3
  cp "$file" "$O/$name.orig"; local before; before=$(sha256sum < "$file")
  perl -0pi -e "$expr" "$file"
  if cmp -s "$file" "$O/$name.orig"; then echo "$name: MUTANT NOT APPLIED" | tee -a $O/mutate.out; return; fi
  git diff -- "$file" > "$O/$name.diff"
  $CG cargo test "$@" --no-fail-fast > "$O/$name.log" 2>&1; local rc=$?
  cp "$O/$name.orig" "$file"; local after; after=$(sha256sum < "$file")
  [ "$before" = "$after" ] || echo "$name: RESTORE MISMATCH" | tee -a $O/mutate.out
  echo "$name: exit $rc; failed: $(grep -E '^test .* FAILED|^    [a-z_:]+$' "$O/$name.log" | grep -v '^failures' | sed 's/^test //; s/ \.\.\. FAILED//; s/^ *//' | sort -u | tr '\n' ' ')" | tee -a $O/mutate.out
}
: > $O/mutate.out
# 1. The block bound one ulp too low (the leaf's own ask): every block's bound below its best covered document.
run ulp-low crates/persia-engine/src/score.rs \
  's/(\.map\(\|p\| self\.product\(slot, p\.tf, p\.norm\)\)\n\s*\.fold\(0\.0, f64::max\))/$1\n            .next_down()/' \
  -p persia-engine --features test-hooks --test skip_pairs --test pruning --test block_path --test search_counters --lib
# 2. The writer drops a block's last pair (the pairs no longer cover the shortest documents).
run drop-last-pair crates/persia-engine/src/segment/write/terms.rs \
  's/(entry\.pairs = bounding_pairs\(&mut docs, normalization\);)/$1\n                if let Some(i) = entry.pairs.iter().rposition(|p| p.tf != 0).filter(|\&i| i > 0) { entry.pairs[i] = BlockPair::NONE; }/' \
  -p persia-engine --test segment --test skip_pairs
# 3. The reader no longer checks the pairs' order.
run no-order-check crates/persia-engine/src/segment/read/postings.rs \
  's/&& \(b\.tf >= a\.tf \|\| b\.norm >= a\.norm\)/\&\& false/' \
  -p persia-engine --test segment
# 4. The writer merges into three pairs, not four (a looser bound, still a bound).
run three-pairs crates/persia-engine/src/segment/pairs.rs \
  's/if frontier\.len\(\) <= BLOCK_PAIRS \{/if frontier.len() <= 3 {/; s/for k in 1\.\.BLOCK_PAIRS \{/for k in 1..3 {/; s/for k in \(0\.\.BLOCK_PAIRS\)\.rev\(\) \{/for k in (0..3).rev() {/' \
  -p persia-engine --test skip_pairs --test pruning --test segment --lib
# 5. The per-document path no longer checks a document against its block's pairs (SPEC §7.3).
run no-pairs-check-doc crates/persia-engine/src/search/word.rs \
  's/            if block\.is_some_and\(\|b\| weighted > b\.bound_tf\) \{\n                return Err\(above_pairs\(field\.field, doc\)\);\n            \}\n//' \
  -p persia-engine --test segment
# 6. The block path no longer checks a run against the block's pairs.
run no-pairs-check-run crates/persia-engine/src/search/word.rs \
  's/if !scorer\.score_run\(tfs, held_norms, self\.bound_tf, scores\) \{/if !scorer.score_run(tfs, held_norms, self.bound_tf, scores) \&\& false {/' \
  -p persia-engine --test segment
# 7. Verify no longer checks coverage.
run no-verify-coverage crates/persia-engine/src/segment/read/verify.rs \
  's/\.any\(\|&\(tf, norm\)\| !covered\(b\.pairs\(\), tf, norm\)\)/.any(|\&(tf, norm)| !covered(b.pairs(), tf, norm) \&\& false)/' \
  -p persia-engine --test segment
# 8. The block bound takes only the first pair (the old loose max_tf at the first pair's norm: not a bound).
run first-pair-only crates/persia-engine/src/score.rs \
  's/            \.pairs\(\)\n            \.iter\(\)\n            \.map\(\|p\| self\.product/            .pairs()\n            .iter()\n            .take(1)\n            .map(|p| self.product/' \
  -p persia-engine --features test-hooks --test skip_pairs --test pruning --test segment
echo "mutations done $(date -Is)" | tee -a $O/mutate.out
git status --short crates/*/src
