#!/bin/sh
# After the final criterion run: the final interleaved A/B (base vs the head's bench binary, the rows the first after
# run moved, two rounds), then the two eligible compare runs. No tracked file is edited while this runs.
set -u
T=/tmp/persia-wave8/t33; R=/home/tomasito/dev/persia
cp $R/target/release/deps/search-6c7330087a9c11c8 $T/bin/search-head-final2
sha256sum $T/bin/search-head-final2 >> $T/out/binaries-ab.sha256
HEAD=head-final2 ABDIR=ab4 $T/ab.sh
$T/compare.sh 2
