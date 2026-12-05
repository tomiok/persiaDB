#!/bin/sh
# t12: frame-pointer perf records of cold opens: <rN> <rw|ro>, 10 cold opens (each after a verified eviction) in one
# record, then the split. Usage: rec.sh r1 rw
set -u
T=/tmp/persia-wave8/t12; O=$T/out; S=$T/scripts; P=$T/pcache/pcache; F=$T/idx/bench.persia; R=$1; MODE=$2
fail() { echo "STOP: $*"; exit 1; }
SHA=b7f398a2d90e3c00b704f99a4850eeed51023d373aab2242718e54d7b6696f51
mkdir -p $O/perf; D=$O/perf/cold-$MODE-$R.data; [ -e $D ] && fail "$D exists"
[ "$(sha256sum < $F | cut -d' ' -f1)" = $SHA ] || fail "sha before"
flag=""; [ $MODE = ro ] && flag=--read-only
$S/machine-state.sh "before rec $MODE $R"
cat > $O/perf/loop-$MODE-$R.sh <<EOS
#!/bin/sh
for i in 1 2 3 4 5 6 7 8 9 10; do
  $P evict $F > /dev/null || exit 3
  r=\$($P resident $F)
  echo "\$r" >> $O/perf/cold-$MODE-$R.resident
  case "\$r" in *resident_pages=0/*) ;; *) echo "not evicted: \$r"; exit 4;; esac
  $T/bin/cold_open-fp-head $F $flag --query dimensions >> $O/perf/cold-$MODE-$R.jsonl || exit 5
done
EOS
chmod +x $O/perf/loop-$MODE-$R.sh
perf record -e cycles -F 20000 --call-graph fp -o $D -- $O/perf/loop-$MODE-$R.sh 2> $O/perf/cold-$MODE-$R.record.err || fail "perf record exit $?"
[ -s $D ] || fail "no record"
perf report -i $D --comm cold_open-fp-he --no-children --sort sym --stdio 2>/dev/null | head -80 > $O/perf/cold-$MODE-$R.self.txt
perf report -i $D --comm cold_open-fp-he --children --sort sym --stdio -g none 2>/dev/null | head -120 > $O/perf/cold-$MODE-$R.children.txt
[ "$(sha256sum < $F | cut -d' ' -f1)" = $SHA ] || fail "sha after"
$S/machine-state.sh "after rec $MODE $R"
echo "REC OK $D"
