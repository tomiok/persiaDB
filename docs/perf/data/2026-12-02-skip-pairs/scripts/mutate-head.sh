#!/bin/bash
# 15.2.33 mutation sanity at the branch head (after the review fix-ups and the hot-path commits): each mutant applied to
# one src file, its diff taken against the saved original (`diff -u`, so untracked files show too), the named tests run,
# the file restored byte for byte.
set -u
R=/home/tomasito/dev/persia; O=/tmp/persia-wave8/t33/out/mutations-head; CG=/tmp/persia-wave8/cg
cd $R || exit 1
echo "head $(git rev-parse HEAD) (plus the uncommitted tests and doc comments of this fix-up)" > $O/mutate.out
run() { # name file perl-expr cargo-test-args...
  local name=$1 file=$2 expr=$3; shift 3
  cp "$file" "$O/$name.orig"; local before; before=$(sha256sum < "$file")
  perl -0pi -e "$expr" "$file"
  if cmp -s "$file" "$O/$name.orig"; then echo "$name: MUTANT NOT APPLIED" | tee -a $O/mutate.out; return; fi
  diff -u "$O/$name.orig" "$file" > "$O/$name.diff"
  $CG cargo test "$@" --no-fail-fast > "$O/$name.log" 2>&1; local rc=$?
  cp "$O/$name.orig" "$file"; local after; after=$(sha256sum < "$file")
  [ "$before" = "$after" ] || echo "$name: RESTORE MISMATCH" | tee -a $O/mutate.out
  rm -f "$O/$name.orig"
  echo "$name: exit $rc; failed: $(grep -E '^test .* FAILED' "$O/$name.log" | sed 's/^test //; s/ \.\.\. FAILED//' | sort -u | tr '\n' ' ')" | tee -a $O/mutate.out
}
E=crates/persia-engine/src
run ulp-low $E/score.rs 's/(\.map\(\|p\| self\.product\(slot, p\.tf, p\.norm\)\)\n\s*\.fold\(0\.0, f64::max\))/$1\n            .next_down()/' -p persia-engine --features test-hooks --test skip_pairs --test pruning --test block_path
run drop-last-pair $E/segment/write/terms.rs 's/(entry\.pairs = bounding_pairs\(&mut docs, normalization\);)/$1\n                if let Some(i) = entry.pairs.iter().rposition(|p| p.tf != 0).filter(|\&i| i > 0) { entry.pairs[i] = BlockPair::NONE; }/' -p persia-engine --test segment --test skip_pairs
run no-order-check $E/segment/read/postings.rs 's/&& \(b\.tf >= a\.tf \|\| b\.norm >= a\.norm\)/\&\& false/' -p persia-engine --test segment
run three-pairs $E/segment/pairs.rs 's/if frontier\.len\(\) <= BLOCK_PAIRS \{/if frontier.len() <= 3 {/; s/for k in 1\.\.BLOCK_PAIRS \{/for k in 1..3 {/; s/for k in \(0\.\.BLOCK_PAIRS\)\.rev\(\) \{/for k in (0..3).rev() {/' -p persia-engine --test skip_pairs --test pruning --test segment --lib
run dp-max $E/segment/pairs.rs 's/let v = prev\.min\(value\(i, j\)\);/let v = prev.max(value(i, j));/' -p persia-engine --lib
run no-pairs-check-doc $E/search/word.rs 's/            if block\.is_some_and\(\|b\| weighted > b\.bound_tf\) \{\n                return Err\(above_pairs\(field\.field, doc\)\);\n            \}\n//' -p persia-engine --test segment
run no-pairs-check-run $E/score.rs 's/over \|= weighted > bound;/over |= false;/' -p persia-engine --test segment
run no-pairs-check-field-hits $E/search/word.rs 's/            if block\.is_some_and\(\|b\| scorer\.product\(field\.slot, tf, norm\) > b\.bound_tf\) \{\n                return Err\(above_pairs\(field\.field, doc\)\);\n            \}\n//' -p persia-engine --test segment
run run-fails-whole $E/search/word.rs 's/                    held = 0;/                    return Err(above_pairs(field, docs.first().copied().unwrap_or(0)));/' -p persia-engine --test segment
run no-verify-coverage $E/segment/read/verify.rs 's/\.any\(\|&\(tf, norm\)\| !covered\(b\.pairs\(\), tf, norm\)\)/.any(|\&(tf, norm)| !covered(b.pairs(), tf, norm) \&\& false)/' -p persia-engine --test segment
run first-pair-only $E/score.rs 's/            \.pairs\(\)\n            \.iter\(\)\n            \.map\(\|p\| self\.product/            .pairs()\n            .iter()\n            .take(1)\n            .map(|p| self.product/' -p persia-engine --features test-hooks --test skip_pairs --test pruning
run stale-bound-cache $E/search/word.rs 's/                Some\(\(last, tf\)\) if last == block\.last_docid => tf,/                Some((_, tf)) => tf,/' -p persia-engine --test skip_pairs --test pruning --test block_path
run min-norms-off $E/segment/read/postings.rs 's/            return self\.min_norms\.get\(k\)\.copied\(\);/            return self.min_norms.get(k).map(|n| n.saturating_add(1));/' -p persia-engine --test segment
run bound-of-tfs-order $E/score.rs 's/let sum: f64 = tfs\.iter\(\)\.take\(self\.fields\.len\(\)\)\.filter_map\(\|t\| \*t\)\.sum\(\);/let sum: f64 = tfs.iter().take(self.fields.len()).rev().filter_map(|t| *t).sum();/' -p persia-engine --lib --test skip_pairs
echo "mutations done $(date -Is)" | tee -a $O/mutate.out
git status --short crates/*/src
