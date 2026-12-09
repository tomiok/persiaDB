#!/usr/bin/perl
# 15.2.56, cycles by line: one function of one kind of binary, old against head, from the perf records' samples
# (samples61.sh). The function must be the same on both sides, instruction for instruction (dis61.pl's form; GOT
# slots and anonymous constants apart), else this stops: then a line of old is a line of head and the two sides'
# cycles sit side by side.
# Writes four tables (10^6 cycles, the mean of a side's records; with --old-dec and --head-dec also 10^6 µops the
# decoder dispatched, from the records of that event, the samples' periods summed; -own.tsv was added after the
# other three were first made, from the batch's review, and the three made again are the same):
#   <out>-insn.tsv   offset, address at old, at head, cycles old, head, head minus old, [decoder old, head,] the
#                    instruction, its source line at the head: the innermost function addr2line -i gives, as
#                    "fn@file:line", then "(in <the function it ends up in>@file:line, N deep)" when inlined
#   <out>-line.tsv   the same summed by source line, the whole inline chain as the label ("fn@file:line <
#                    caller@file:line ...", innermost first, generic arguments and module paths cut, paths cut
#                    to the file's name; the head's label, old's beside it): cycles old, head, head minus old,
#                    [decoder old, head,] instructions, first offset, the label, old's label ("=" when every
#                    instruction of the line has the head's label at old, else old's labels, " | " between them)
#   <out>-own.tsv    the same summed by the function's own source line, the last frame of each instruction's
#                    chain (everything inlined into a line of the function counts for that line): cycles old,
#                    head, head minus old, [decoder old, head,] instructions, the line
#   <out>-loop.tsv   by loop. The function is cut into basic blocks at its jumps; a loop is a strongly connected
#                    component of that graph, and the loops inside it are those of the component without its
#                    head (the block entered from outside). Per loop: the head's offset, depth (1: outermost),
#                    the enclosing loop's head, blocks, instructions, lowest and highest offset, cycles old,
#                    head, head minus old, [decoder old, head,] cycles of its own (not in a loop inside it) old,
#                    head, [decoder of its own old, head,] the calls made in it. An indirect jump has no edge
#                    here, so a loop closed only through a jump table is not seen.
# Usage: post61.pl --sym <regex> --old <binary> --head <binary> --old-samples a,b,c --head-samples a,b,c
#                  [--old-dec a,b,c --head-dec a,b,c] --out <prefix>
# Corrected after its runs, from the review of #173 (2026-12-08): dis61.pl is the one next to this script, it, nm
# and addr2line run without a shell; -line.tsv's old label was the first instruction's, now every one of the
# line's; the committed tables made again are the same, byte for byte (no line there has two old labels).
use strict; use warnings; use FindBin;
my %o; while (@ARGV) { my $k = shift; $k =~ s/^--// or die "bad argument $k\n"; $o{$k} = shift; }
for (qw(sym old head old-samples head-samples out)) { die "missing --$_\n" unless defined $o{$_} }
my $DIS = "$FindBin::RealBin/dis61.pl";   # the dis61.pl next to this script
sub run { my ($what, @cmd) = @_;   # a command's output lines, no shell; $what names it and its binary
  open my $h, '-|', @cmd or die "STOP: cannot run $what: $!\n"; my @l = <$h>;
  close $h or die "STOP: $what failed" . ($! ? ": $!" : sprintf(' (status %d)', $? >> 8)) . "\n"; @l }
sub dis { my ($bin) = @_; my @r = map { chomp; [split /\t/] } run("$DIS on $bin", $^X, $DIS, $bin, $o{sym});
  die "STOP: dis $bin\n" unless @r; \@r }
sub msym { my ($bin) = @_; my @m = grep { /$o{sym}/ } run("nm on $bin", 'nm', '-S', '--defined-only', $bin);
  die "STOP: symbol in $bin\n" unless @m == 1; (split ' ', $m[0])[3] }
sub sums { my ($files, $sym) = @_; my %c; my @f = split /,/, $files;
  for my $f (@f) { open my $h, '<', $f or die "STOP: $f\n"; while (<$h>) { chomp; my ($p, $s, $off) = split /\t/; $c{hex $off} += $p if $s eq $sym } }
  $_ /= (1e6 * @f) for values %c; \%c }
sub short { my ($x) = @_;   # a function's name without its generic arguments and module paths
  if ($x =~ /^</) {   # <Type<..> as Trait<..>>::method<..>  ->  Type::method
    my ($depth, $i) = (0, 0);
    for (; $i < length $x; $i++) { my $c = substr $x, $i, 1; $depth++ if $c eq '<'; if ($c eq '>') { $depth--; last unless $depth } }
    my ($ty, $rest) = (substr($x, 1, $i - 1), substr($x, $i + 1));
    $ty =~ s/<.*$//; $ty =~ s/ as .*$//; $rest =~ s/<.*$//; $x = "$ty$rest";
  } else { $x =~ s/<.*$// }
  $x =~ s/(?<![A-Za-z0-9_])(?:[a-z_0-9]+::)+(?=[A-Za-z_\{])//g; $x =~ s/::$//; $x }
sub lines { my ($bin, $d) = @_; my %l;   # the addresses as arguments: addr2line reads stdin only without them
  my @out = run("addr2line on $bin", 'addr2line', '-e', $bin, '-a', '-i', '-f', '-C', map { '0x' . $_->[1] } @$d);
  my ($cur, @chain);
  my $flush = sub { $l{$cur} = join ' < ', @chain if defined $cur };
  for (my $i = 0; $i < @out; $i++) { chomp(my $x = $out[$i]);
    if ($x =~ /^0x([0-9a-f]+)$/) { $flush->(); $cur = hex $1; @chain = (); next }
    chomp(my $loc = $out[++$i]); $loc =~ s{^.*/}{}; $loc =~ s/ \(discriminator \d+\)//; $x = short($x);
    push @chain, "$x\@$loc" }
  $flush->(); \%l }
my ($do, $dh) = (dis($o{old}), dis($o{head}));
die "STOP: the function has " . @$do . " instructions at old and " . @$dh . " at the head\n" unless @$do == @$dh;
for my $i (0 .. $#$do) { my ($a, $b) = ($do->[$i], $dh->[$i]);
  next if $a->[0] eq $b->[0] && ($a->[2] eq $b->[2] || ($a->[2] =~ /_DYNAMIC|anon\./ && $b->[2] =~ /_DYNAMIC|anon\./));
  die "STOP: instruction $i differs: $a->[0] $a->[2] | $b->[0] $b->[2]\n" }
my ($co, $ch) = (sums($o{'old-samples'}, msym($o{old})), sums($o{'head-samples'}, msym($o{head})));
my $dec = defined $o{'old-dec'}; my ($xo, $xh) = $dec ? (sums($o{'old-dec'}, msym($o{old})), sums($o{'head-dec'}, msym($o{head}))) : ({}, {});
my ($lo, $lh) = (lines($o{old}, $do), lines($o{head}, $dh));
my %known = map { hex($_->[0]) => 1 } @$do;
for my $h ($co, $ch, $xo, $xh) { for (keys %$h) { die sprintf("STOP: a sample at +0x%x is not at an instruction\n", $_) unless $known{$_} } }
my @I = map { my $off = hex $_->[0]; { off => $off, ao => $do->[$_->[3]][1], ah => $_->[1], ins => $_->[2],
  co => $co->{$off} // 0, ch => $ch->{$off} // 0, xo => $xo->{$off} // 0, xh => $xh->{$off} // 0,
  lh => $lh->{hex $_->[1]} // '?', lo => $lo->{hex $do->[$_->[3]][1]} // '?' } } map { [@{$dh->[$_]}, $_] } 0 .. $#$dh;
sub d { $dec ? (sprintf('%.3f', $_[0]), sprintf('%.3f', $_[1])) : () }
open my $f, '>', "$o{out}-insn.tsv" or die;
sub inner { my @c = split / < /, $_[0]; @c > 1 ? "$c[0] (in $c[-1], " . (@c - 1) . " deep)" : $c[0] }
printf $f "%s\n", join "\t", sprintf('%x', $_->{off}), $_->{ao}, $_->{ah}, sprintf('%.3f', $_->{co}), sprintf('%.3f', $_->{ch}), sprintf('%+.3f', $_->{ch} - $_->{co}), d($_->{xo}, $_->{xh}), $_->{ins}, inner($_->{lh}) for @I;
close $f;
my (%L, @order);
for (@I) { my $k = $_->{lh}; push @order, $k unless $L{$k}; my $e = $L{$k} //= { n => 0, first => $_->{off}, lo => [], seen => {} };
  push @{$e->{lo}}, $_->{lo} unless $e->{seen}{$_->{lo}}++;   # every distinct old label of the line, in the order first seen
  $e->{$_} += 0 for qw(co ch xo xh); $e->{co} += $_->{co}; $e->{ch} += $_->{ch}; $e->{xo} += $_->{xo}; $e->{xh} += $_->{xh}; $e->{n}++ }
open $f, '>', "$o{out}-line.tsv" or die;
for my $k (sort { ($L{$b}{ch} - $L{$b}{co}) <=> ($L{$a}{ch} - $L{$a}{co}) } @order) { my $e = $L{$k};
  next unless $e->{co} + $e->{ch} + $e->{xo} + $e->{xh} > 0;   # a line no sample fell on is left out
  printf $f "%s\n", join "\t", sprintf('%.3f', $e->{co}), sprintf('%.3f', $e->{ch}), sprintf('%+.3f', $e->{ch} - $e->{co}), d($e->{xo}, $e->{xh}), $e->{n}, sprintf('%x', $e->{first}), $k,
    (@{$e->{lo}} == 1 && $e->{lo}[0] eq $k) ? "=" : join(' | ', @{$e->{lo}}) }
close $f;
my (%W, @worder);   # by the function's own source line: the last frame of an instruction's inline chain
for (@I) { my $k = (split / < /, $_->{lh})[-1]; push @worder, $k unless $W{$k}; my $e = $W{$k} //= { n => 0 };
  $e->{$_} += 0 for qw(co ch xo xh); $e->{co} += $_->{co}; $e->{ch} += $_->{ch}; $e->{xo} += $_->{xo}; $e->{xh} += $_->{xh}; $e->{n}++ }
open $f, '>', "$o{out}-own.tsv" or die;
for my $k (sort { $W{$b}{ch} <=> $W{$a}{ch} } @worder) { my $e = $W{$k};
  next unless $e->{co} + $e->{ch} + $e->{xo} + $e->{xh} > 0;
  printf $f "%s\n", join "\t", sprintf('%.3f', $e->{co}), sprintf('%.3f', $e->{ch}), sprintf('%+.3f', $e->{ch} - $e->{co}), d($e->{xo}, $e->{xh}), $e->{n}, $k }
close $f;
# --- loops: the function's control-flow graph, its strongly connected components, nested ---
my %at; $at{$I[$_]{off}} = $_ for 0 .. $#I;
my %leader = (0 => 1);
for my $i (0 .. $#I) { my $x = $I[$i];
  if ($x->{ins} =~ /^(j[a-z]+) \+0x([0-9a-f]+)$/) { $leader{hex $2} = 1; $leader{$I[$i + 1]{off}} = 1 if $i < $#I }
  elsif ($x->{ins} =~ /^(jmp|ret|ud2)\b/) { $leader{$I[$i + 1]{off}} = 1 if $i < $#I } }
my @B; my %blk;   # blocks: first and last instruction index, successors
for my $i (0 .. $#I) { if ($leader{$I[$i]{off}}) { push @B, { a => $i, b => $i, id => scalar @B } } $B[-1]{b} = $i; $blk{$i} = $#B }
for my $b (@B) { my $x = $I[$b->{b}]; my @s;
  if ($x->{ins} =~ /^(j[a-z]+) \+0x([0-9a-f]+)$/) { push @s, $blk{$at{hex $2}}; push @s, $b->{id} + 1 if $1 ne 'jmp' && $b->{id} < $#B }
  elsif ($x->{ins} =~ /^(jmp|ret|ud2)\b/) { }   # out of the function, or an indirect jump: no edge kept
  else { push @s, $b->{id} + 1 if $b->{id} < $#B }
  $b->{s} = \@s }
sub sccs { my ($in) = @_; my (%idx, %low, %on, @st, @out); my $n = 0;   # Tarjan, iterative, over the blocks in %$in
  for my $r (sort { $a <=> $b } keys %$in) { next if defined $idx{$r};
    my @work = ([$r, 0]); $idx{$r} = $low{$r} = $n++; push @st, $r; $on{$r} = 1;
    while (@work) { my ($v, $k) = @{$work[-1]}; my @s = grep { $in->{$_} } @{$B[$v]{s}};
      if ($k < @s) { $work[-1][1]++; my $w = $s[$k];
        if (!defined $idx{$w}) { $idx{$w} = $low{$w} = $n++; push @st, $w; $on{$w} = 1; push @work, [$w, 0] }
        elsif ($on{$w}) { $low{$v} = $idx{$w} if $idx{$w} < $low{$v} } }
      else { pop @work; if (@work) { my $p = $work[-1][0]; $low{$p} = $low{$v} if $low{$v} < $low{$p} }
        if ($low{$v} == $idx{$v}) { my @c; while (1) { my $w = pop @st; $on{$w} = 0; push @c, $w; last if $w == $v }
          push @out, [sort { $a <=> $b } @c] if @c > 1 || grep { $_ == $v } @{$B[$v]{s}} } } } }
  @out }
my @L;
sub nest { my ($set, $depth, $parent) = @_;
  for my $c (sccs($set)) { my %in = map { $_ => 1 } @$c;
    my @entries = grep { my $v = $_; $v == 0 || grep { !$in{$_->{id}} && grep { $_ == $v } @{$_->{s}} } @B } @$c;   # blocks entered from outside the loop
    my $hd = @entries ? $entries[0] : $c->[0];
    my $l = { hd => $hd, blocks => $c, depth => $depth, parent => $parent, kids => [] }; push @L, $l; push @{$parent->{kids}}, $l if $parent;
    my %rest = %in; delete $rest{$hd}; nest(\%rest, $depth + 1, $l) } }
nest({ map { $_ => 1 } 0 .. $#B }, 1, undef);
open $f, '>', "$o{out}-loop.tsv" or die;
for my $l (sort { $I[$B[$a->{hd}]{a}]{off} <=> $I[$B[$b->{hd}]{a}]{off} || $a->{depth} <=> $b->{depth} } @L) {
  my %inner; for my $k (@{$l->{kids}}) { $inner{$_} = 1 for @{$k->{blocks}} }
  my (%s, %calls, $n, $lo, $hi); $n = 0;
  for my $bid (@{$l->{blocks}}) { for my $i ($B[$bid]{a} .. $B[$bid]{b}) { my $x = $I[$i]; $n++;
    $lo = $x->{off} if !defined $lo || $x->{off} < $lo; $hi = $x->{off} if !defined $hi || $x->{off} > $hi;
    for my $k (qw(co ch xo xh)) { $s{$k} += $x->{$k}; $s{"own$k"} += $x->{$k} unless $inner{$bid} }
    $calls{$1}++ if $x->{ins} =~ /^call (.*)$/ } }
  $s{$_} //= 0 for map { ($_, "own$_") } qw(co ch xo xh);
  printf $f "%s\n", join "\t", sprintf('%x', $I[$B[$l->{hd}]{a}]{off}), $l->{depth}, $l->{parent} ? sprintf('%x', $I[$B[$l->{parent}{hd}]{a}]{off}) : '-', scalar(@{$l->{blocks}}), $n, sprintf('%x', $lo), sprintf('%x', $hi),
    sprintf('%.3f', $s{co}), sprintf('%.3f', $s{ch}), sprintf('%+.3f', $s{ch} - $s{co}), d($s{xo}, $s{xh}), sprintf('%.3f', $s{ownco}), sprintf('%.3f', $s{ownch}), d($s{ownxo}, $s{ownxh}),
    join('; ', map { "$_ x$calls{$_}" } sort keys %calls) }
close $f;
my ($to, $th) = (0, 0); $to += $_->{co}, $th += $_->{ch} for @I;
printf "%s: %d instructions, %d lines, %d loops; cycles old %.1f, head %.1f (%+.1f %%)\n", $o{out}, scalar(@I), scalar(@order), scalar(@L), $to, $th, $to ? ($th / $to - 1) * 100 : 0;
