#!/bin/sh
# 15.2.14 builds at a7ed4c2: bench `segment` and `keyword_columns` (main checkout, its target dir); bench `search` with
# relaxed_facets on the 13-segment fixture (t39-13seg worktree, 13seg.patch, target-13seg; context, never committed).
set -u
R=/home/tomasito/dev/persia; T=/tmp/persia-wave8/t39; O=$T/out; CG=/tmp/persia-wave8/cg; S=/home/tomasito/dev/persia-wt/t39-13seg
fail() { echo "STOP: $*"; exit 1; }
touch $O/build-14.stamp
[ "$(git -C $R rev-parse --short=7 HEAD)" = a7ed4c2 ] && [ -z "$(git -C $R status --porcelain --untracked-files=no)" ] || fail head
cd $R && CARGO_TARGET_DIR=$R/target $CG cargo bench -p persia-engine --bench segment --bench keyword_columns --no-run > $O/build-bench-14.log 2>&1 || fail benches
cd $S && CARGO_TARGET_DIR=$T/target-13seg $CG cargo bench -p persia-engine --bench search --no-run > $O/build-bench-13seg.log 2>&1 || fail 13seg
newest() { ls -t $1 2>/dev/null | grep -v '\.d$' | head -1; }
for x in "segment:$R/target/release/deps/segment-*" "keyword_columns:$R/target/release/deps/keyword_columns-*" "search-13seg:$T/target-13seg/release/deps/search-*"; do
  n=${x%%:*}; b=$(newest "${x#*:}"); [ -x "$b" ] && [ "$b" -nt $O/build-14.stamp ] || fail "stale $n $b"; cp $b $T/bin/bench-$n-head; done
(cd $T/bin && sha256sum bench-segment-head bench-keyword_columns-head bench-search-13seg-head) > $O/binaries-14.sha256; cat $O/binaries-14.sha256
