#!/bin/sh
# t42 placement check: the base (t42-base + the bench widths) and h2 (d56316e + the width 0/64 paths) segment and
# search bench binaries with every function 64-byte aligned, own target dirs; then numeric_key_cursor, facets/deep and
# search_suite/sorted alternating base, h2, h2, base (criterion-abalign, --save-baseline al-<side>-r<run>).
set -u
T=/tmp/persia-wave8/t42; O=$T/out/ab-align; CG=/tmp/persia-wave8/cg; mkdir -p $O
fail() { echo "STOP: $*"; exit 1; }
touch $O/build.stamp
for x in base:/home/tomasito/dev/persia-wt/t42-base:base-bench-widths.patch h2:/home/tomasito/dev/persia:width64.patch; do s=${x%%:*}; r=${x#*:}; w=${r%%:*}; p=${r#*:}
  git -C $w diff | cmp -s - $T/scripts/$p || fail "$w diff is not $p"
  cd $w && RUSTFLAGS="-C llvm-args=-align-all-functions=6" CARGO_TARGET_DIR=$T/target-align-$s $CG cargo bench -p persia-engine --bench segment --bench search --no-run > $O/build-$s.log 2>&1 || fail "build $s"
  for n in segment search; do b=$(ls -t $T/target-align-$s/release/deps/$n-* | grep -v '\.d$' | head -1); [ -x "$b" ] && [ "$b" -nt $O/build.stamp ] || fail "stale $n $s"; cp $b $T/bin/bench-$n-$s-align; done
done
(cd $T/bin && sha256sum bench-*-align) > $O/binaries.sha256; cat $O/binaries.sha256
quiet() { k=0; while [ $k -lt 30 ]; do l=$(cut -d' ' -f1 /proc/loadavg); [ "$(echo "$l < 1.0" | bc)" = 1 ] && return; sleep 10; k=$((k+1)); done; echo "load did not settle: $(cat /proc/loadavg)"; }
for x in base:1 h2:1 h2:2 base:2; do side=${x%%:*}; run=${x#*:}
  for y in 'segment:^segment_columns/numeric_key_cursor$' 'search:^(search_suite/sorted|search_relaxed/facets/deep)$'; do n=${y%%:*}; f=${y#*:}
    quiet; $T/machine-state.sh "before ab-align $n $side r$run" > /dev/null
    cd $T && CRITERION_HOME=$T/criterion-abalign/$n $T/bin/bench-$n-$side-align --bench --save-baseline al-$side-r$run "$f" > $O/$n-$side-r$run.log 2>&1; s=$?
    $T/machine-state.sh "after ab-align $n $side r$run exit $s" > /dev/null; echo "ab-align $n $side r$run exit $s $(date -Is)"; [ $s = 0 ] || exit 1
  done
done
echo "ab-align done $(date -Is)"
