#!/bin/bash
# t42 mutation check: mut42.sh <name> <file> <line> <sed expr> <test cmd...>: applies the sed to that line only,
# checks the file changed and the mutant compiles (the test command's build), runs the tests, restores the exact
# bytes from git, and reports caught / survived / not compiled.
set -u
T=/tmp/persia-wave8/t42; name=$1; file=$2; line=$3; expr=$4; shift 4
cd /home/tomasito/dev/persia
cp "$file" $T/out/mut/$name.orig
sed -i "${line}${expr}" "$file"
if cmp -s "$file" $T/out/mut/$name.orig; then echo "$name: sed changed nothing"; exit 2; fi
diff $T/out/mut/$name.orig "$file" > $T/out/mut/$name.diff
/tmp/persia-wave8/cg "$@" > $T/out/mut/$name.log 2>&1; s=$?
cp $T/out/mut/$name.orig "$file"; cmp -s "$file" $T/out/mut/$name.orig || { echo "$name: RESTORE FAILED"; exit 3; }
if grep -qE "^error(\[E[0-9]+\])?:" $T/out/mut/$name.log && ! grep -q "test result" $T/out/mut/$name.log; then echo "$name: NOT COMPILED"; exit 4; fi
if [ $s -ne 0 ] && grep -qE "test result: FAILED|panicked" $T/out/mut/$name.log; then echo "$name: caught ($(grep -E '^    [a-z_:]+$' $T/out/mut/$name.log | tr -d ' ' | sort -u | tr '\n' ' '))"; else echo "$name: SURVIVED (exit $s)"; fi
