push   %rbp
push   %r15
push   %r14
push   %r13
push   %r12
push   %rbx
mov    0x18(%rsi),%r10
mov    0x10(%rsi),%r11
mov    %r10,%r9
add    %r11,%r9
mov    $0xffffffffffffffff,%r15
cmovb  %r15,%r9
mov    %rdi,%rax
mov    0x8(%rsi),%rdi
mov    %rdi,%r14
sub    %r11,%r14
setae  %bl
cmp    $0x4,%r14
setae  %bpl
test   %bpl,%bl
je TARGET <SYM>
mov    (%rsi),%r14
mov    %r11,%rbx
add    $0x4,%rbx
cmovb  %r15,%rbx
mov    (%r14,%r11,1),%ebp
mov    %ecx,%ecx
inc    %rcx
xor    %r11d,%r11d
test   $0x1,%dl
cmovne %rcx,%r11
lea    0x7f(%r11),%rcx
cmp    %rbp,%rcx
jbe TARGET <SYM>
shl    $0x20,%rbp
or     $0x7,%rbp
mov    %rbp,%rdx
jmp TARGET <SYM>
xor    %edx,%edx
sub    %r11,%rdi
cmovb  %rdx,%rdi
mov    $0x4,%ecx
movl   $0x0,(%rax)
mov    %r9,0x8(%rax)
mov    %rdx,0x10(%rax)
mov    %rcx,0x18(%rax)
mov    %rdi,0x20(%rax)
pop    %rbx
pop    %r12
pop    %r13
pop    %r14
pop    %r15
pop    %rbp
ret
mov    %r10,%rcx
add    %rbx,%rcx
cmovae %rcx,%r15
cmp    %rbx,%rdi
jbe TARGET <SYM>
movzbl (%r14,%rbx,1),%edx
cmp    $0x21,%rdx
jae TARGET <SYM>
inc    %rbx
mov    %edx,%r15d
shl    $0x4,%r15d
xor    %ecx,%ecx
sub    %rbx,%rdi
cmovae %rdi,%rcx
cmp    %rcx,%r15
jbe TARGET <SYM>
add    %rbx,%r10
mov    $0xffffffffffffffff,%rdx
cmovae %r10,%rdx
movl   $0x0,(%rax)
mov    %rdx,0x8(%rax)
movq   $0x0,0x10(%rax)
mov    %r15,0x18(%rax)
mov    %rcx,0x20(%rax)
jmp TARGET <SYM>
xor    %edx,%edx
sub    %rbx,%rdi
cmovb  %rdx,%rdi
mov    $0x1,%ecx
mov    %r15,%r9
jmp TARGET <SYM>
shl    $0x8,%edx
or     $0x200004,%rdx
mov    $0x1,%ecx
mov    %r15,%r9
jmp TARGET <SYM>
mov    %rbx,%rcx
add    %r15,%rcx
mov    $0xffffffffffffffff,%r12
cmovb  %r12,%rcx
mov    %rcx,-0x18(%rsp)
mov    %edx,%ecx
shl    %cl,%r12
test   %dl,%dl
je TARGET <SYM>
mov    %rbp,-0x10(%rsp)
add    %rbx,%r14
not    %r12
add    %r14,%r15
lea    0x4(%r14),%rbp
mov    %r14,-0x20(%rsp)
mov    (%r14),%r13d
mov    %r13d,%ecx
and    %r12d,%ecx
mov    %ecx,(%r8)
lea    0x10(%r8),%rbx
mov    $0x20,%edi
mov    $0x1fc,%r10d
jmp TARGET <SYM>
mov    0xc(%rbp),%r14d
add    $0x10,%rbp
mov    %edi,%ecx
shl    %cl,%r14
or     %r14,%r13
add    $0x20,%edi
mov    %r13d,%ecx
and    %r12d,%ecx
mov    %ecx,(%rbx)
add    $0xfffffffffffffff0,%r10
add    $0x10,%rbx
cmp    $0xc,%r10
jbe TARGET <SYM>
sub    %edx,%edi
mov    %edx,%ecx
shr    %cl,%r13
cmp    %edx,%edi
jae TARGET <SYM>
mov    %r15,%rcx
sub    %rbp,%rcx
cmp    $0xc,%rcx
ja TARGET <SYM>
mov    %r15,%rbp
xor    %r14d,%r14d
jmp TARGET <SYM>
mov    -0x20(%rsp),%rcx
lea    0x8(%rcx),%rbp
mov    0x4(%rcx),%r13d
mov    %r13d,%ecx
and    %r12d,%ecx
mov    %ecx,0x4(%r8)
lea    0x14(%r8),%rbx
mov    $0x20,%edi
mov    $0x1f8,%r10d
jmp TARGET <SYM>
mov    0xc(%rbp),%r14d
add    $0x10,%rbp
mov    %edi,%ecx
shl    %cl,%r14
or     %r14,%r13
add    $0x20,%edi
mov    %r13d,%ecx
and    %r12d,%ecx
mov    %ecx,(%rbx)
add    $0xfffffffffffffff0,%r10
add    $0x10,%rbx
cmp    $0xc,%r10
jbe TARGET <SYM>
sub    %edx,%edi
mov    %edx,%ecx
shr    %cl,%r13
cmp    %edx,%edi
jae TARGET <SYM>
mov    %r15,%rcx
sub    %rbp,%rcx
cmp    $0xd,%rcx
jae TARGET <SYM>
mov    %r15,%rbp
xor    %r14d,%r14d
jmp TARGET <SYM>
mov    -0x20(%rsp),%rcx
lea    0xc(%rcx),%rbp
mov    0x8(%rcx),%r13d
mov    %r13d,%ecx
and    %r12d,%ecx
mov    %ecx,0x8(%r8)
lea    0x18(%r8),%rbx
mov    $0x20,%edi
mov    $0x1f4,%r10d
jmp TARGET <SYM>
mov    0xc(%rbp),%r14d
add    $0x10,%rbp
mov    %edi,%ecx
shl    %cl,%r14
or     %r14,%r13
add    $0x20,%edi
mov    %r13d,%ecx
and    %r12d,%ecx
mov    %ecx,(%rbx)
add    $0xfffffffffffffff0,%r10
add    $0x10,%rbx
cmp    $0xc,%r10
jbe TARGET <SYM>
sub    %edx,%edi
mov    %edx,%ecx
shr    %cl,%r13
cmp    %edx,%edi
jae TARGET <SYM>
mov    %r15,%rcx
sub    %rbp,%rcx
cmp    $0xd,%rcx
jae TARGET <SYM>
mov    %r15,%rbp
xor    %r14d,%r14d
jmp TARGET <SYM>
mov    %r15,-0x8(%rsp)
mov    -0x20(%rsp),%r15
mov    0xc(%r15),%r13d
add    $0x10,%r15
mov    %r13d,%ecx
and    %r12d,%ecx
mov    %ecx,0xc(%r8)
lea    0x1c(%r8),%rbx
mov    $0x20,%edi
mov    $0x1f0,%r10d
mov    -0x10(%rsp),%rbp
jmp TARGET <SYM>
mov    0xc(%r15),%r14d
add    $0x10,%r15
mov    %edi,%ecx
shl    %cl,%r14
or     %r14,%r13
add    $0x20,%edi
mov    %r13d,%ecx
and    %r12d,%ecx
mov    %ecx,(%rbx)
add    $0xfffffffffffffff0,%r10
add    $0x10,%rbx
cmp    $0xc,%r10
jbe TARGET <SYM>
sub    %edx,%edi
mov    %edx,%ecx
shr    %cl,%r13
cmp    %edx,%edi
jae TARGET <SYM>
mov    -0x8(%rsp),%r14
mov    %r14,%rcx
sub    %r15,%rcx
cmp    $0xd,%rcx
jae TARGET <SYM>
mov    %r14,%r15
xor    %r14d,%r14d
jmp TARGET <SYM>
movl   $0x0,(%r8)
lea    0x10(%r8),%rcx
mov    $0x1fc,%edi
data16 data16 data16 data16 data16 cs nopw 0x0(%rax,%rax,1)
movl   $0x0,(%rcx)
add    $0xfffffffffffffff0,%rdi
add    $0x10,%rcx
cmp    $0xc,%rdi
ja TARGET <SYM>
movl   $0x0,0x4(%r8)
lea    0x14(%r8),%rcx
mov    $0x1f8,%edi
data16 cs nopw 0x0(%rax,%rax,1)
movl   $0x0,(%rcx)
add    $0xfffffffffffffff0,%rdi
add    $0x10,%rcx
cmp    $0xc,%rdi
ja TARGET <SYM>
movl   $0x0,0x8(%r8)
lea    0x18(%r8),%rcx
mov    $0x1f4,%edi
data16 cs nopw 0x0(%rax,%rax,1)
movl   $0x0,(%rcx)
add    $0xfffffffffffffff0,%rdi
add    $0x10,%rcx
cmp    $0xc,%rdi
ja TARGET <SYM>
movl   $0x0,0xc(%r8)
lea    0x1c(%r8),%rcx
mov    $0x1f0,%edi
data16 cs nopw 0x0(%rax,%rax,1)
movl   $0x0,(%rcx)
add    $0xfffffffffffffff0,%rdi
add    $0x10,%rcx
cmp    $0xc,%rdi
ja TARGET <SYM>
xor    %ecx,%ecx
cs nopw 0x0(%rax,%rax,1)
mov    (%r8,%rcx,1),%edi
add    %r11,%rdi
mov    %rdi,%r10
shr    $0x20,%r10
jne TARGET <SYM>
mov    %edi,(%r8,%rcx,1)
mov    0x4(%r8,%rcx,1),%r10d
lea    (%rdi,%r10,1),%r11
inc    %r11
mov    %r11,%rdi
shr    $0x20,%rdi
jne TARGET <SYM>
mov    %r11d,0x4(%r8,%rcx,1)
add    $0x8,%rcx
inc    %r11
cmp    $0x200,%rcx
jne TARGET <SYM>
mov    0x1fc(%r8),%ecx
cmp    %ebp,%ecx
jne TARGET <SYM>
mov    -0x18(%rsp),%rcx
mov    %rcx,0x10(%rsi)
mov    %ebp,0x4(%rax)
mov    %dl,0x8(%rax)
movl   $0xffffffff,(%rax)
jmp TARGET <SYM>
movb   $0x5,0x10(%rax)
movl   $0x20,0x14(%rax)
movl   $0x0,(%rax)
mov    %r9,0x8(%rax)
jmp TARGET <SYM>
movl   $0x0,(%rax)
mov    %r9,0x8(%rax)
movb   $0x6,0x10(%rax)
mov    %ebp,0x14(%rax)
mov    %ecx,0x18(%rax)
jmp TARGET <SYM>
