#!/bin/sh
# 15.2.56, cycles by line: everything read from rec61.sh's records, after the session, from the same binaries
# (checked by SHA-256). Nothing is timed here. Per kind of binary (aa, af: the adapter aligned, and aligned with
# frame pointers; da, df: the driver likewise) and side (old 196c6b1, head 4f00e71), three records of cycles and
# three of the µops the decoder dispatched (a sample every 200 003). A side's figure is the mean of its three
# records, in 10^6 (cycles, or µops), a sample counting for its period.
#   symbols-<kind>.tsv      by symbol: head minus old, old, head (cycles), then the same three for the decoder's
#                           µops, the symbol demangled; symbols under 10^6 cycles on both sides left out
#   same-<kind>.tsv         same61.pl's verdict for each symbol of 10 x 10^6 cycles or more on a side: the same
#                           instructions on both sides or not, their count, addresses and sizes
#   <kind>-<fn>-line.tsv, -own.tsv, -loop.tsv   post61.pl's tables for the two functions the leaf names (ts:
#                           top_sorted over a segment view; adv: Postings::advance), with the decoder's µops;
#                           the driver aligned as §9.10's (da) has no line tables, so its line tables are one
#                           line
#   <kind>-<fn>-insn.tsv    the same by instruction, kept for the two kinds where a side is slow (aa, df)
#   codelines-<kind>.tsv    (aa, df) by 64-byte line of code, both sides, the lines of 2 x 10^6 cycles or decoder
#                           µops or more: side, the line's address, its index among 64 (address / 64 mod 64),
#                           cycles, decoder µops, the symbol with most of its cycles
#   sets-<kind>.tsv         by that index, over every line of the binary's own functions (a sample in the C
#                           library or outside any symbol is in neither table): old's lines that hold 0.1 % or
#                           more of those cycles, old's cycles, old's decoder µops, then the head's three
#   callers-<kind>.tsv      (frame-pointer kinds, from the call-graph records) cycles by a function and its two
#                           callers, for the functions of the block lookup and the two the leaf names: head minus
#                           old, old, head, function, caller, the caller's caller; rows under 0.5 x 10^6 on both
#                           sides left out
#   annotate/<kind>-<side>-<fn>.txt   (aa, df) `perf annotate --stdio -l` of the first record: by line, then by
#                           instruction, as perf prints it (per cent of the function's samples), the paths of
#                           the scratch tree and of the checkouts cut
# After the tables were first made, from the batch's review: a perf script that fails stops this (samples61.sh's
# status, the call-graph records each read to a file), the call-graph records are checked to be there with the
# others, and samples older than their record are made again. The tables made again are the same, byte for byte.
# Usage: post61.sh [kinds, default "aa af da df"]
set -u
T=/tmp/persia-wave8/t49; O=$T/final61; B=$O/bin; P=$O/prof; S=$T/scripts; D=$O/tables
K=${1:-aa af da df}
TS='top_sortedINtNtB4_9interrupt13InterruptibleNtNtB6_4view11SegmentViewE'; ADV='8Postings7advance$'
fail() { echo "STOP: $*"; exit 1; }
mkdir -p $D/annotate
(cd $B && sha256sum -c --quiet $O/SHA256SUMS) || fail "binaries changed"
bin() { case $1 in aa) echo $B/$2/adapter-persia-aligned;; af) echo $B/$2/adapter-persia-afp;; da) echo $B/$2/first_pass-aligned;; df) echo $B/$2/first_pass-afp;; *) fail "kind $1";; esac; }
for k in $K; do
  for side in old head; do
    b=$(bin $k $side)
    for r in 1 2 3; do for x in "" -dec; do
      [ -s $P/$k-$side-$r$x.data ] || fail "no record $k-$side-$r$x"
      # the samples are made again unless they are there and newer than their record
      if [ ! -s $P/$k-$side-$r$x.samples ] || [ ! $P/$k-$side-$r$x.samples -nt $P/$k-$side-$r$x.data ]; then
        $S/samples61.sh $P/$k-$side-$r$x.data > $P/$k-$side-$r$x.tmp && mv $P/$k-$side-$r$x.tmp $P/$k-$side-$r$x.samples || fail "samples $k-$side-$r$x"
      fi
      [ -s $P/$k-$side-$r$x.samples ] || fail "samples $k-$side-$r$x (empty)"
    done; done
    case $k in *f) for r in 1 2 3; do [ -s $P/$k-$side-$r-cg.data ] || fail "no record $k-$side-$r-cg"; done;; esac
    # mangled symbol -> address and demangled name (nm lists the same symbols in the same order with and without -C)
    nm --defined-only $b | awk '$2 ~ /^[tTwW]$/ { print $1 "\t" $3 }' > $D/.$k-$side.nm || fail "nm $k $side"
    nm -C --defined-only $b | awk '$2 ~ /^[tTwW]$/ { a = $1; $1 = ""; $2 = ""; sub(/^  /, ""); print a "\t" $0 }' > $D/.$k-$side.nmc || fail "nm -C $k $side"
    [ "$(wc -l < $D/.$k-$side.nm)" = "$(wc -l < $D/.$k-$side.nmc)" ] || fail "nm and nm -C disagree for $k $side"
    paste $D/.$k-$side.nm $D/.$k-$side.nmc | awk -F'\t' '$1 == $3 { print $2 "\t" $1 "\t" $4 }' > $D/.$k-$side.map
  done
  # by symbol
  for side in old head; do for x in "" -dec; do
    cat $P/$k-$side-1$x.samples $P/$k-$side-2$x.samples $P/$k-$side-3$x.samples | awk -F'\t' 'FNR == NR { name[$1] = $3; next } { c[($2 in name) ? name[$2] : $2] += $1 } END { for (s in c) printf "%s\t%.3f\n", s, c[s] / 3e6 }' $D/.$k-$side.map - > $D/.$k-$side$x.sym
  done; done
  awk -F'\t' 'FILENAME ~ /old\.sym$/ { o[$1] = $2; a[$1] = 1 } FILENAME ~ /head\.sym$/ { h[$1] = $2; a[$1] = 1 } FILENAME ~ /old-dec\.sym$/ { xo[$1] = $2 } FILENAME ~ /head-dec\.sym$/ { xh[$1] = $2 }
    END { for (s in a) if (o[s] >= 1 || h[s] >= 1) printf "%+.3f\t%.3f\t%.3f\t%+.3f\t%.3f\t%.3f\t%s\n", h[s] - o[s], o[s], h[s], xh[s] - xo[s], xo[s], xh[s], s }' \
    $D/.$k-old.sym $D/.$k-head.sym $D/.$k-old-dec.sym $D/.$k-head-dec.sym | sort -t"$(printf '\t')" -k1,1gr > $D/symbols-$k.tsv
  awk -F'\t' '{ o += $2; h += $3; xo += $5; xh += $6 } END { printf "%s: symbols of 10^6 cycles or more: cycles old %.1f head %.1f (%+.2f %%); decoder uops old %.1f head %.1f\n", k, o, h, (h / o - 1) * 100, xo, xh }' k=$k $D/symbols-$k.tsv
  # which of the symbols of 10 x 10^6 cycles or more are the same code on both sides
  awk -F'\t' '$2 >= 10 || $3 >= 10 { print $7 }' $D/symbols-$k.tsv | $S/same61.pl $(bin $k old) $(bin $k head) > $D/same-$k.tsv || fail "same61.pl $k"
  # the two functions
  for f in ts adv; do [ $f = ts ] && re="$TS" || re="$ADV"
    $S/post61.pl --sym "$re" --old $(bin $k old) --head $(bin $k head) \
      --old-samples $P/$k-old-1.samples,$P/$k-old-2.samples,$P/$k-old-3.samples --head-samples $P/$k-head-1.samples,$P/$k-head-2.samples,$P/$k-head-3.samples \
      --old-dec $P/$k-old-1-dec.samples,$P/$k-old-2-dec.samples,$P/$k-old-3-dec.samples --head-dec $P/$k-head-1-dec.samples,$P/$k-head-2-dec.samples,$P/$k-head-3-dec.samples \
      --out $D/$k-$f || fail "post61.pl $k $f"
  done
  # by 64-byte line of code
  : > $D/codelines-$k.tsv
  for side in old head; do
    { for r in 1 2 3; do sed 's/^/c\t/' $P/$k-$side-$r.samples; sed 's/^/d\t/' $P/$k-$side-$r-dec.samples; done; } | MAP=$D/.$k-$side.map SIDE=$side perl -F'\t' -lane '
      BEGIN { open M, "<", $ENV{MAP} or die; while (<M>) { chomp; @m = split /\t/; $addr{$m[0]} = hex $m[1]; $name{$m[0]} = $m[2] } }
      next unless exists $addr{$F[2]}; $l = ($addr{$F[2]} + hex $F[3]) >> 6;
      if ($F[0] eq "c") { $c{$l} += $F[1]; $s{$l}{$F[2]} += $F[1] } else { $d{$l} += $F[1] }
      END { for $l (sort { $a <=> $b } keys %{{ %c, %d }}) { ($top) = sort { $s{$l}{$b} <=> $s{$l}{$a} } keys %{$s{$l} // {}};
        printf "%s\t%x\t%d\t%.3f\t%.3f\t%s\n", $ENV{SIDE}, $l << 6, $l & 63, ($c{$l} // 0) / 3e6, ($d{$l} // 0) / 3e6, defined $top ? $name{$top} : "-" } }' >> $D/codelines-$k.tsv || fail "codelines $k $side"
  done
  awk -F'\t' '{ tot[$1] += $4 } { row[NR] = $0 } END { for (i = 1; i <= NR; i++) { split(row[i], f, "\t"); s = f[1]; i6 = f[3]; if (f[4] >= tot[s] * 0.001) n[s, i6]++; c[s, i6] += f[4]; d[s, i6] += f[5] }
    for (i6 = 0; i6 < 64; i6++) printf "%d\t%d\t%.3f\t%.3f\t%d\t%.3f\t%.3f\n", i6, n["old", i6], c["old", i6], d["old", i6], n["head", i6], c["head", i6], d["head", i6] }' $D/codelines-$k.tsv > $D/sets-$k.tsv
  case $k in   # the two kinds where a side is slow keep their instructions and their lines of code
    aa|df) awk -F'\t' '$4 >= 2 || $5 >= 2' $D/codelines-$k.tsv > $D/codelines-$k.tmp && mv $D/codelines-$k.tmp $D/codelines-$k.tsv;;
    *) rm -f $D/codelines-$k.tsv $D/$k-ts-insn.tsv $D/$k-adv-insn.tsv;;
  esac
  # perf annotate of the first record, as perf prints it
  case $k in aa|df) ann="old head";; *) ann="";; esac   # the two kinds where a side is slow
  for side in $ann; do for f in ts adv; do
    [ $f = ts ] && pat='persia_engine::search::sort::top_sorted::<persia_engine::search::interrupt::Interruptible<persia_engine::view::SegmentView>,' || pat='<persia_engine::segment::read::postings::Postings>::advance$'
    sym=$(perf script -i $P/$k-$side-1.data -F ip,sym 2>/dev/null | sed -E 's/^ *[0-9a-f]+ +//' | grep -E -- "^${pat}" | grep -vF 'spec_from_iter' | sort | uniq -c | sort -rn | head -1 | sed -E 's/^ *[0-9]+ //')
    [ -n "$sym" ] || fail "annotate: no symbol for $k $side $f"
    perf annotate --stdio -l -i $P/$k-$side-1.data -s "$sym" 2>/dev/null | sed "s|$O/bin/||g; s|/home/tomasito/dev/persia-wt/t49-base/||g; s|/home/tomasito/dev/persia/||g" > $D/annotate/$k-$side-$f.txt
    [ "$(wc -l < $D/annotate/$k-$side-$f.txt)" -gt 50 ] || fail "annotate $k $side $f (short)"
  done; done
  # callers, from the call-graph records
  case $k in *f)
    for side in old head; do
      # each record's stacks to a file of its own, so that a perf script that fails stops this (the records were
      # checked to be there above); the three files are then read together
      for r in 1 2 3; do perf script --no-inline -i $P/$k-$side-$r-cg.data -F period,ip,sym > $D/.$k-$side-$r.stacks 2>/dev/null && [ -s $D/.$k-$side-$r.stacks ] || fail "perf script $k-$side-$r-cg"; done
      cat $D/.$k-$side-1.stacks $D/.$k-$side-2.stacks $D/.$k-$side-3.stacks | perl -ne '
        chomp; if (/^\s*(\d+)\s*$/) { $p = $1; @st = (); next } if (/^\s*$/) { if (defined $p && @st) { $k = join "\t", map { $st[$_] // "-" } 0 .. 2; $c{$k} += $p } undef $p; next }
        push @st, $1 if defined $p && @st < 3 && /^\s+[0-9a-f]+\s+(.*)$/;
        END { for (sort keys %c) { ($leaf) = split /\t/; next unless $leaf =~ /cache::BlockCache>::|cache::State>::|hashbrown::map::HashMap<persia_engine::segment::read::cache::Key|RawTable<\(persia_engine::segment::read::cache::Key|stream::Stream>::block|postings::Postings>::advance$|search::sort::top_sorted::</; printf "%.3f\t%s\n", $c{$_} / 3e6, $_ } }' > $D/.$k-$side.callers || fail "callers $k $side"
    done
    awk -F'\t' 'FNR == NR { o[$2 "\t" $3 "\t" $4] = $1; a[$2 "\t" $3 "\t" $4] = 1; next } { h[$2 "\t" $3 "\t" $4] = $1; a[$2 "\t" $3 "\t" $4] = 1 } END { for (s in a) if (o[s] >= 0.5 || h[s] >= 0.5) printf "%+.3f\t%.3f\t%.3f\t%s\n", h[s] - o[s], o[s], h[s], s }' $D/.$k-old.callers $D/.$k-head.callers | sort -t"$(printf '\t')" -k1,1gr > $D/callers-$k.tsv;;
  esac
done
rm -f $D/.*.nm $D/.*.nmc $D/.*.map $D/.*.sym $D/.*.callers $D/.*.stacks
echo "POST61 OK $D"
