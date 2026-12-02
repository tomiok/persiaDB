mov    %rsi,%r8
sub    %rdx,%r8
jb TARGET <SYM>
lea    (%rdi,%rdx,4),%rsi
mov    $0x1,%eax
cmp    $0x2,%r8
jb TARGET <SYM>
nopl   0x0(%rax,%rax,1)
cmp    %ecx,(%rsi,%rax,4)
jae TARGET <SYM>
add    %rax,%rax
cmp    %r8,%rax
jb TARGET <SYM>
mov    %rax,%r10
shr    $1,%r10
cmp    %rax,%r8
cmovb  %r8,%rax
sub    %r10,%rax
xor    %edi,%edi
cmp    %r10,%r8
lea    (%rsi,%r10,4),%rsi
mov    $0x4,%r8d
cmovae %rsi,%r8
mov    %rax,%r9
cmovb  %rdi,%r9
add    %r10,%rdx
mov    $0xffffffffffffffff,%rsi
cmovae %rdx,%rsi
test   %r9,%r9
je TARGET <SYM>
cmp    $0x1,%r9
je TARGET <SYM>
xor    %edi,%edi
data16 data16 data16 data16 cs nopw 0x0(%rax,%rax,1)
mov    %rax,%rdx
shr    $1,%rdx
lea    (%rdx,%rdi,1),%r9
cmp    %ecx,(%r8,%r9,4)
cmovb  %r9,%rdi
sub    %rdx,%rax
cmp    $0x1,%rax
ja TARGET <SYM>
cmp    %ecx,(%r8,%rdi,4)
adc    $0x0,%rdi
add    %rdi,%rsi
mov    $0xffffffffffffffff,%rax
cmovae %rsi,%rax
ret
mov    %rsi,%rax
ret
