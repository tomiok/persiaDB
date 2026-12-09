#!/usr/bin/perl
# 15.2.56, cycles by line: one function's instructions from a binary, with what moves between two builds taken
# out, so that two builds of the same code compare equal. Output: offset in the function (hex), the address (hex),
# the instruction. A jump inside the function is written with its target's offset ("jne +0x1a0"); a call or a jump
# out of it with the target's symbol alone; a %rip-relative operand loses its displacement ("D(%rip)") and keeps
# objdump's symbol for it without the address.
# Usage: dis61.pl <binary> <regex of the mangled symbol, one match> > function.dis
# Corrected after its runs, from the review of #173 (2026-12-08): nm and objdump run without a shell (list-form
# open), each failure names the binary; the output is unchanged (byte for byte on the binaries of the tables).
# Corrected again, from the second review of #173 (2026-12-09): a tool killed by a signal is reported with the
# signal's number (it read "(status 0)"). The output is unchanged.
use strict; use warnings;
my ($bin, $re) = @ARGV; die "usage: dis61.pl <binary> <symbol regex>\n" unless defined $re;
sub run { my @cmd = @_;   # a command's output lines, no shell; the binary is the last argument
  open my $h, '-|', @cmd or die "STOP: cannot run $cmd[0] on $cmd[-1]: $!\n"; my @l = <$h>;
  close $h or die "STOP: $cmd[0] failed on $cmd[-1]" . ($! ? ": $!" : ($? & 127 ? sprintf(' (signal %d)', $? & 127) : sprintf(' (status %d)', $? >> 8))) . "\n"; @l }
my @m = grep { /$re/ } run('nm', '-S', '--defined-only', $bin);
die "STOP: " . scalar(@m) . " symbols match $re in $bin\n" unless @m == 1;
my ($st, $sz) = map { hex } (split ' ', $m[0])[0, 1]; my $en = $st + $sz;
my $n = 0;
my @range = (sprintf('--start-address=0x%x', $st), sprintf('--stop-address=0x%x', $en));
for (run('objdump', '-d', '--no-show-raw-insn', '-C', @range, $bin)) {
  next unless /^\s*([0-9a-f]+):\t(.*)$/; my ($a, $ins) = (hex $1, $2);
  if ($ins =~ /^(j[a-z]+|call|jmp)\s+([0-9a-f]+)\s+<(.*)>\s*$/) {
    my ($op, $t, $sym) = ($1, hex $2, $3);
    if ($t >= $st && $t < $en) { $ins = sprintf '%s +0x%x', $op, $t - $st } else { $sym =~ s/\+0x[0-9a-f]+$//; $ins = "$op <$sym>" }
  }
  if ($ins =~ /\(%rip\)/) { $ins =~ s/-?0x[0-9a-f]+\(%rip\)/D(%rip)/g; $ins =~ s/\s+#\s+[0-9a-f]+\s+</ # </ }
  $ins =~ s/\s+$//; $ins =~ s/\s+/ /g;
  printf "%x\t%x\t%s\n", $a - $st, $a, $ins; $n++;
}
die "STOP: no instruction in $bin\n" unless $n;
