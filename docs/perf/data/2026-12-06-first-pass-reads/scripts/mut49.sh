#!/bin/bash
# 15.2.49 mutation check: each mutant replaces one line (found by its exact text, which must occur once in its file),
# must compile, and must make at least one of its tests fail. Files are restored from a copy, never with git checkout.
# Derived from 15.2.43's mut43.sh. Usage: mut49.sh [mutants file]
set -u
R=${MUT_ROOT:-/home/tomasito/dev/persia}; T=/tmp/persia-wave8/t49; O=$T/mut; CG=/tmp/persia-wave8/cg; M=${1:-$T/scripts/mutants49.txt}
mkdir -p $O; cd $R || exit 1
fail() { echo "STOP: $*"; exit 1; }
[ -z "$(git status --porcelain --untracked-files=no)" ] || fail "tree dirty: commit first, so a restore can be checked against HEAD"
touch $O/start.stamp
# id § file § original line § mutant line § cargo test args (several runs separated by ;;)
while IFS='§' read -r id file orig mutant tests; do
  case "$id" in ''|'#'*) continue;; esac
  [ -e "$O/$id.result" ] && continue
  n=$(grep -cxF -- "$orig" "$file"); [ "$n" = 1 ] || { echo "$id: the original line occurs $n times in $file" | tee "$O/$id.result"; continue; }
  line=$(grep -nxF -- "$orig" "$file" | cut -d: -f1)
  cp "$file" "$O/$id.orig" || fail "copy $file"
  awk -v n="$line" -v t="$mutant" 'NR == n { print t; next } { print }' "$O/$id.orig" > "$file"
  echo "== $id $file:$line" > "$O/$id.log"; diff "$O/$id.orig" "$file" >> "$O/$id.log"
  echo "$tests" | sed 's/;;/\n/g' | grep -v '^$' | while read -r args; do
    # shellcheck disable=SC2086
    $CG cargo test $args >> "$O/$id.log" 2>&1; echo "exit $? for: $args" >> "$O/$id.log"
  done
  status=survived
  if grep -q "^error\[E\|^error: could not compile\|^error: expected\|^error: unexpected" "$O/$id.log"; then status=did-not-compile
  elif grep -q "test result: FAILED\|^exit [1-9][0-9]* for" "$O/$id.log"; then status=killed
  fi
  cp "$O/$id.orig" "$file" || fail "restore $file"
  cmp -s "$O/$id.orig" "$file" || fail "restore check $file"
  failing=$(grep -E "^test .* FAILED$" "$O/$id.log" | sort -u | head -4 | sed 's/^test //; s/ \.\.\. FAILED$//' | tr '\n' ' ')
  echo "$id $status ($file:$line): $failing" | tee "$O/$id.result"
done < $M
find $R/crates -name "*.proptest-regressions" -newer $O/start.stamp -print > $O/stray-regressions.txt
git status --porcelain --untracked-files=no > $O/git-status-after.txt
[ -s $O/git-status-after.txt ] && fail "tree differs from HEAD after the restores: $(cat $O/git-status-after.txt)"
echo "MUT DONE; stray regressions: $(wc -l < $O/stray-regressions.txt)"
