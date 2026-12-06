#!/bin/sh
# 15.2.45: the cold_open driver at the head (ec4cada5 + the 15.2.47 patch, worktree w45) and two prototypes of read_at
# that do not zero the frame buffer, built one after the other in one target directory. Usage: build45.sh
set -u
W=/home/tomasito/dev/persia-wt/w45; C=/tmp/persia-wave8/w10/cold; T=/tmp/persia-wave8/w10/target-w45; CG=/tmp/persia-wave8/cg
fail() { echo "STOP: $*"; exit 1; }
mkdir -p $C/bin $C/build
cd $W || fail "no $W"
F=crates/persia-storage/src/container.rs; FF=crates/persia-storage/src/container/file.rs
cp $F $C/build/container.rs.head; cp $FF $C/build/file.rs.head
build() { # side
  touch $C/build/$1.stamp
  git -C $W diff > $C/build/$1.diff
  CARGO_TARGET_DIR=$T $CG cargo build --release -p persia --example cold_open > $C/build/$1.log 2>&1 || fail "build $1"
  b=$T/release/examples/cold_open
  [ -x $b ] && [ $b -nt $C/build/$1.stamp ] || fail "stale $1"
  cp $b $C/bin/cold_open-$1
}
build head
# calloc: `vec![0; len]` asks the allocator for zeroed memory (fresh mmap pages for large sizes), so nothing writes it
# before the pread; the faults move into the kernel's copy.
perl $C/edit-calloc.pl $F > $C/build/c.tmp && cp $C/build/c.tmp $F
grep -q 'let mut buf = vec!\[0_u8; len\];' $F || fail "calloc not applied"
build calloc
cp $C/build/container.rs.head $F
# readbuf: std's read_to_end over `Take<&File>` after a seek reads into the vector's spare capacity without zeroing it
# (File implements read_buf); the faults again happen in the kernel's copy.
perl $C/edit-readbuf-container.pl $F > $C/build/c.tmp && cp $C/build/c.tmp $F
grep -q 'file.read_vec_at(offset, len)' $F || fail "readbuf not applied in container.rs"
perl $C/edit-readbuf-file.pl $FF > $C/build/f.tmp && cp $C/build/f.tmp $FF
[ "$(grep -c 'fn read_vec_at' $FF)" = 2 ] || fail "readbuf not applied in file.rs"
build readbuf
cp $C/build/container.rs.head $F; cp $C/build/file.rs.head $FF
(cd $C/bin && sha256sum cold_open-head cold_open-calloc cold_open-readbuf) | tee $C/build/binaries.sha256
cmp -s $C/bin/cold_open-head $C/bin/cold_open-calloc && fail "calloc binary is the head's"
cmp -s $C/bin/cold_open-head $C/bin/cold_open-readbuf && fail "readbuf binary is the head's"
echo BUILD45 OK
