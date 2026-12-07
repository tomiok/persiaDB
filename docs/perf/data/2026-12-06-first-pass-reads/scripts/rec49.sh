#!/bin/sh
# 15.2.49: frame-pointer perf records of the cold first query and cold pass: <rN> <rw|ro>, 10 cold runs (each after a
# verified eviction) in one record: the open, the first query, then the term, and and phrase rows of the pass. Then the
# split. Derived from 15.2.43's rec43.sh. Usage: rec49.sh r1 rw
set -u
T=/tmp/persia-wave8/t49; O=$T/perf; P=$T/bin/pcache; F=$T/idx/bench.persia; R=$1; MODE=$2
CSV=/tmp/persia-wave8/t49/state-phase2.csv  # phase 2: copied to the data directory as profiling-state-phase2.csv (phase 1 wrote profiling-state.csv)
fail() { echo "STOP: $*"; exit 1; }
SHA=b7f398a2d90e3c00b704f99a4850eeed51023d373aab2242718e54d7b6696f51
mkdir -p $O; D=$O/cold-$MODE-$R.data; [ -e $D ] && fail "$D exists"
[ "$(sha256sum < $F | cut -d' ' -f1)" = $SHA ] || fail "sha before"
flag=""; [ $MODE = ro ] && flag=--read-only
state() { s=$(/tmp/persia-wave8/state $CSV "$1 load1=$(cut -d' ' -f1 /proc/loadavg)"); case $s in *,performance,1,1,*) ;; *) fail "profiling state: $s";; esac; }
state "before rec $MODE $R"
cat > $O/loop-$MODE-$R.sh <<EOS
#!/bin/sh
for i in 1 2 3 4 5 6 7 8 9 10; do
  $P evict $F > /dev/null || exit 3
  r=\$($P resident $F)
  echo "\$r" >> $O/cold-$MODE-$R.resident
  case "\$r" in *resident_pages=0/*) ;; *) echo "not evicted: \$r"; exit 4;; esac
  $T/bin/first_pass-fp-base $F $flag --pass --kinds term,and,phrase > $O/cold-$MODE-$R.\$i.jsonl || exit 5
done
EOS
chmod +x $O/loop-$MODE-$R.sh
perf record -e cycles -F 20000 --call-graph fp -o $D -- $O/loop-$MODE-$R.sh 2> $O/cold-$MODE-$R.record.err || fail "perf record exit $?"
[ -s $D ] || fail "no record"
perf script -i $D --comm first_pass-fp-b 2>/dev/null | inferno-collapse-perf > $O/cold-$MODE-$R.folded || fail fold
awk -f $T/scripts/split49.awk $O/cold-$MODE-$R.folded | sort > $O/cold-$MODE-$R.split.txt
perf report -i $D --comm first_pass-fp-b --no-children --sort sym --stdio 2>/dev/null | head -80 > $O/cold-$MODE-$R.self.txt
[ "$(sha256sum < $F | cut -d' ' -f1)" = $SHA ] || fail "sha after"
state "after rec $MODE $R"
echo "REC OK $D"
