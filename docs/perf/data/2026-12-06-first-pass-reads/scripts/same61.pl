#!/usr/bin/perl
# 15.2.56, cycles by line: which functions are the same code on both sides. For every symbol named on stdin (one
# demangled name a line, as nm -C prints it) the two binaries' instructions are compared in dis61.pl's form (jumps
# by offset, calls by symbol, %rip-relative operands without their displacement; GOT slots and anonymous constants
# apart). Output: verdict (same, differs, only-old, only-head, neither: not a symbol of either binary, several: a
# name two symbols have), instructions old, head, lines of the comparison that differ, address old, head, size
# old, head (hex), the name. A disassembly that fails or is empty stops this, and so do nm and nm -C when they do
# not list the same addresses (both checks added after the tables were made, from the batch's review; the tables
# made again are the same).
# Usage: same61.pl <old binary> <head binary> < names
use strict; use warnings;
my ($ob, $hb) = @ARGV; die "usage: same61.pl <old binary> <head binary> < names\n" unless defined $hb;
sub syms { my ($bin) = @_; my (%by, @m, @c);
  @m = `nm -S --defined-only $bin`; die "nm $bin\n" if $?; @c = `nm -S -C --defined-only $bin`; die "nm -C $bin\n" if $?;
  die "nm and nm -C disagree\n" unless @m == @c;
  for my $i (0 .. $#m) { my @f = split ' ', $m[$i]; next unless @f == 4 && $f[2] =~ /^[tTwW]$/;
    die "nm and nm -C disagree at line $i of $bin\n" unless (split ' ', $c[$i])[0] eq $f[0];
    chomp(my $d = $c[$i]); $d =~ s/^\S+\s+\S+\s+\S\s+//; push @{$by{$d}}, { addr => hex $f[0], size => hex $f[1] } }
  \%by }
sub dis { my ($bin, $s) = @_; my @r;
  open my $d, '-|', sprintf('objdump -d --no-show-raw-insn -C --start-address=0x%x --stop-address=0x%x %s', $s->{addr}, $s->{addr} + $s->{size}, $bin) or die;
  while (<$d>) { next unless /^\s*([0-9a-f]+):\t(.*)$/; my ($a, $ins) = (hex $1, $2);
    if ($ins =~ /^(j[a-z]+|call|jmp)\s+([0-9a-f]+)\s+<(.*)>\s*$/) { my ($op, $t, $sym) = ($1, hex $2, $3);
      if ($t >= $s->{addr} && $t < $s->{addr} + $s->{size}) { $ins = sprintf '%s +0x%x', $op, $t - $s->{addr} } else { $sym =~ s/\+0x[0-9a-f]+$//; $ins = "$op <$sym>" } }
    if ($ins =~ /\(%rip\)/) { $ins =~ s/-?0x[0-9a-f]+\(%rip\)/D(%rip)/g; $ins =~ s/\s+#\s+[0-9a-f]+\s+</ # </; $ins =~ s/# <(_DYNAMIC|anon\.)[^>]*>/# <$1>/ }
    $ins =~ s/\s+$//; $ins =~ s/\s+/ /g; push @r, sprintf('%x %s', $a - $s->{addr}, $ins) }
  close $d or die "STOP: objdump $bin\n"; die sprintf("STOP: no instruction at %x in %s\n", $s->{addr}, $bin) unless @r; \@r }
my ($o, $h) = (syms($ob), syms($hb));
while (my $n = <STDIN>) { chomp $n; next unless length $n;
  my ($so, $sh) = ($o->{$n}, $h->{$n});
  if (!$so || !$sh) { printf "%s\t-\t-\t-\t%s\t%s\t%s\t%s\t%s\n", $so ? 'only-old' : $sh ? 'only-head' : 'neither', $so ? sprintf('%x', $so->[0]{addr}) : '-', $sh ? sprintf('%x', $sh->[0]{addr}) : '-', $so ? sprintf('%x', $so->[0]{size}) : '-', $sh ? sprintf('%x', $sh->[0]{size}) : '-', $n; next }
  if (@$so > 1 || @$sh > 1) { printf "several\t-\t-\t-\t-\t-\t-\t-\t%s\n", $n; next }
  my ($do, $dh) = (dis($ob, $so->[0]), dis($hb, $sh->[0])); my $diff = 0;
  my $max = @$do > @$dh ? @$do : @$dh; for my $i (0 .. $max - 1) { $diff++ unless defined $do->[$i] && defined $dh->[$i] && $do->[$i] eq $dh->[$i] }
  printf "%s\t%d\t%d\t%d\t%x\t%x\t%x\t%x\t%s\n", $diff ? 'differs' : 'same', scalar(@$do), scalar(@$dh), $diff, $so->[0]{addr}, $sh->[0]{addr}, $so->[0]{size}, $sh->[0]{size}, $n }
