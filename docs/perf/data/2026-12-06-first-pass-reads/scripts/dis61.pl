#!/usr/bin/perl
# 15.2.56, cycles by line: one function's instructions from a binary, with what moves between two builds taken
# out, so that two builds of the same code compare equal. Output: offset in the function (hex), the address (hex),
# the instruction. A jump inside the function is written with its target's offset ("jne +0x1a0"); a call or a jump
# out of it with the target's symbol alone; a %rip-relative operand loses its displacement ("D(%rip)") and keeps
# objdump's symbol for it without the address.
# Usage: dis61.pl <binary> <regex of the mangled symbol, one match> > function.dis
use strict; use warnings;
my ($bin, $re) = @ARGV; die "usage: dis61.pl <binary> <symbol regex>\n" unless defined $re;
my @m = grep { /$re/ } `nm -S --defined-only $bin`; die "nm failed\n" if $?;
die "STOP: " . scalar(@m) . " symbols match $re in $bin\n" unless @m == 1;
my ($st, $sz) = map { hex } (split ' ', $m[0])[0, 1]; my $en = $st + $sz;
open my $d, '-|', sprintf('objdump -d --no-show-raw-insn -C --start-address=0x%x --stop-address=0x%x %s', $st, $en, $bin) or die;
my $n = 0;
while (<$d>) {
  next unless /^\s*([0-9a-f]+):\t(.*)$/; my ($a, $ins) = (hex $1, $2);
  if ($ins =~ /^(j[a-z]+|call|jmp)\s+([0-9a-f]+)\s+<(.*)>\s*$/) {
    my ($op, $t, $sym) = ($1, hex $2, $3);
    if ($t >= $st && $t < $en) { $ins = sprintf '%s +0x%x', $op, $t - $st } else { $sym =~ s/\+0x[0-9a-f]+$//; $ins = "$op <$sym>" }
  }
  if ($ins =~ /\(%rip\)/) { $ins =~ s/-?0x[0-9a-f]+\(%rip\)/D(%rip)/g; $ins =~ s/\s+#\s+[0-9a-f]+\s+</ # </ }
  $ins =~ s/\s+$//; $ins =~ s/\s+/ /g;
  printf "%x\t%x\t%s\n", $a - $st, $a, $ins; $n++;
}
close $d or die "objdump failed\n"; die "STOP: no instruction\n" unless $n;
