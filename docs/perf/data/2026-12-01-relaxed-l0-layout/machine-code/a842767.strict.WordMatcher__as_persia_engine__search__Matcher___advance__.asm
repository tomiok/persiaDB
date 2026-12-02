push   %rbp
push   %r15
push   %r14
push   %r13
push   %r12
push   %rbx
sub    $0x88,%rsp
mov    %edx,%ebx
mov    %rsi,%r15
mov    %rdi,%r14
mov    0x58(%rsi),%eax
test   %eax,%eax
je TARGET <SYM>
cmp    $0x1,%eax
jne TARGET <SYM>
mov    0x5c(%r15),%eax
mov    $0x1,%r12b
cmp    %ebx,%eax
jb TARGET <SYM>
movl   $0x1,0x4(%r14)
mov    %eax,0x8(%r14)
jmp TARGET <SYM>
xor    %r12d,%r12d
movl   $0x2,0x58(%r15)
cmpb   $0x0,(%r15)
mov    %r15,0x70(%rsp)
je TARGET <SYM>
movsd  0x8(%r15),%xmm0
movsd  %xmm0,0x50(%rsp)
movzbl 0x70(%r15),%ecx
movsd  0x68(%r15),%xmm0
movsd  %xmm0,0x78(%rsp)
movzbl 0x10(%r15),%eax
mov    0x20(%r15),%r13d
movsd  0x18(%r15),%xmm0
movsd  %xmm0,0x8(%rsp)
mov    0x30(%r15),%rdx
mov    %rdx,0x60(%rsp)
mov    0x38(%r15),%rdx
mov    %rdx,0x80(%rsp)
imul   $0x990,%rdx,%rdx
mov    %rdx,0x58(%rsp)
mov    %r14,0x68(%rsp)
mov    %cl,0x7(%rsp)
cmp    $0x2,%cl
jne TARGET <SYM>
cmp    %r13d,%ebx
setbe  %cl
test   %cl,%al
je TARGET <SYM>
xchg   %ax,%ax
movsd  0x8(%rsp),%xmm0
ucomisd 0x50(%rsp),%xmm0
ja TARGET <SYM>
cmp    %r13d,%ebx
cmovbe %r13d,%ebx
mov    %ebx,%eax
cmp    $0xffffffff,%ebx
je TARGET <SYM>
lea    0x1(%rax),%ebx
cmp    %r13d,%eax
jb TARGET <SYM>
lea    0x10(%rsp),%rdi
mov    %r15,%rsi
mov    %ebx,%edx
call TARGET <SYM>
movzbl 0x10(%rsp),%eax
cmp    $0xff,%al
jne TARGET <SYM>
cmpq   $0x1,0x18(%rsp)
jne TARGET <SYM>
movsd  0x20(%rsp),%xmm0
mov    0x28(%rsp),%r13d
movq   $0x1,0x10(%r15)
movsd  %xmm0,0x8(%rsp)
movsd  %xmm0,0x18(%r15)
mov    %r13d,0x20(%r15)
movsd  0x8(%rsp),%xmm0
ucomisd 0x50(%rsp),%xmm0
jbe TARGET <SYM>
jmp TARGET <SYM>
nopw   0x0(%rax,%rax,1)
movsd  0x8(%rsp),%xmm0
ucomisd 0x50(%rsp),%xmm0
jbe TARGET <SYM>
cmp    %r13d,%ebx
setbe  %cl
test   %cl,%al
je TARGET <SYM>
jmp TARGET <SYM>
cmp    $0xffffffff,%r13d
je TARGET <SYM>
lea    0x1(%r13),%ecx
cmp    %r13d,%ebx
cmova  %ebx,%ecx
test   $0x1,%al
cmovne %ecx,%ebx
movsd  0x78(%rsp),%xmm0
ucomisd 0x50(%rsp),%xmm0
movq   $0x1,0x10(%r15)
movsd  %xmm0,0x18(%r15)
movl   $0xffffffff,0x20(%r15)
mov    $0xffffffff,%r13d
movsd  %xmm0,0x8(%rsp)
jbe TARGET <SYM>
cmpq   $0x0,0x80(%rsp)
je TARGET <SYM>
xor    %r15d,%r15d
test   $0x1,%r12b
je TARGET <SYM>
mov    0x58(%rsp),%r14
mov    0x60(%rsp),%r12
jmp TARGET <SYM>
cmp    %ebp,%eax
cmovb  %eax,%ebp
test   $0x1,%r15b
cmove  %eax,%ebp
mov    $0x1,%r15d
data16 data16 data16 data16 data16 cs nopw 0x0(%rax,%rax,1)
add    $0x990,%r12
add    $0xfffffffffffff670,%r14
je TARGET <SYM>
cmpb   $0x1,0x912(%r12)
jne TARGET <SYM>
mov    0x6f8(%r12),%rax
cmp    $0x7f,%rax
ja TARGET <SYM>
mov    0x4f0(%r12,%rax,4),%eax
cmp    %ebx,%eax
jae TARGET <SYM>
mov    0x918(%r12),%rax
mov    0x10(%rax),%ecx
inc    %ecx
cmp    $0x400,%ecx
jae TARGET <SYM>
mov    %ecx,0x10(%rax)
jmp TARGET <SYM>
movl   $0x0,0x10(%rax)
mov    (%rax),%rdi
mov    0x8(%rax),%rax
call   *0x18(%rax)
cmp    $0x2,%al
jne TARGET <SYM>
lea    0x10(%rsp),%rdi
mov    %r12,%rsi
mov    %ebx,%edx
call   *0x347304(%rip)
movzbl 0x10(%rsp),%eax
cmp    $0xff,%al
jne TARGET <SYM>
cmpl   $0x1,0x14(%rsp)
jne TARGET <SYM>
mov    0x18(%rsp),%eax
jmp TARGET <SYM>
mov    0x58(%rsp),%r14
mov    0x60(%rsp),%r12
nopw   0x0(%rax,%rax,1)
cmpb   $0x1,0x912(%r12)
jne TARGET <SYM>
mov    0x6f8(%r12),%rax
cmp    $0x7f,%rax
ja TARGET <SYM>
mov    0x4f0(%r12,%rax,4),%eax
cmp    %ebx,%eax
jae TARGET <SYM>
nopl   0x0(%rax)
mov    0x918(%r12),%rax
mov    0x10(%rax),%ecx
inc    %ecx
cmp    $0x400,%ecx
jae TARGET <SYM>
mov    %ecx,0x10(%rax)
jmp TARGET <SYM>
nopw   0x0(%rax,%rax,1)
movl   $0x0,0x10(%rax)
mov    (%rax),%rdi
mov    0x8(%rax),%rax
call   *0x18(%rax)
cmp    $0x2,%al
jne TARGET <SYM>
lea    0x10(%rsp),%rdi
mov    %r12,%rsi
mov    %ebx,%edx
call   *0x347257(%rip)
movzbl 0x10(%rsp),%eax
cmp    $0xff,%al
jne TARGET <SYM>
mov    0x18(%rsp),%eax
cmp    %ebp,%eax
mov    %ebp,%ecx
cmovb  %eax,%ecx
test   $0x1,%r15b
cmove  %eax,%ecx
cmpb   $0x0,0x14(%rsp)
mov    $0x1,%eax
cmovne %eax,%r15d
cmovne %ecx,%ebp
add    $0x990,%r12
add    $0xfffffffffffff670,%r14
jne TARGET <SYM>
jmp TARGET <SYM>
cmp    %ebp,%eax
cmovb  %eax,%ebp
test   $0x1,%r15b
cmove  %eax,%ebp
mov    $0x1,%r15d
add    $0x990,%r12
add    $0xfffffffffffff670,%r14
jne TARGET <SYM>
data16 cs nopw 0x0(%rax,%rax,1)
cmp    $0x1,%r15d
mov    0x68(%rsp),%r14
mov    0x70(%rsp),%r15
jne TARGET <SYM>
mov    $0x1,%al
mov    $0x1,%r12b
mov    %ebp,%ebx
cmp    %r13d,%ebp
movzbl 0x7(%rsp),%ecx
ja TARGET <SYM>
jmp TARGET <SYM>
test   $0x1,%al
je TARGET <SYM>
movl   $0x0,0x4(%r14)
jmp TARGET <SYM>
mov    0x38(%r15),%rax
test   %rax,%rax
je TARGET <SYM>
mov    0x30(%r15),%r15
imul   $0x990,%rax,%r13
xor    %ebp,%ebp
test   %r12b,%r12b
je TARGET <SYM>
jmp TARGET <SYM>
cmp    %r12d,%eax
cmovb  %eax,%r12d
test   $0x1,%bpl
cmove  %eax,%r12d
mov    $0x1,%ebp
nopl   0x0(%rax,%rax,1)
add    $0x990,%r15
add    $0xfffffffffffff670,%r13
je TARGET <SYM>
cmpb   $0x1,0x912(%r15)
jne TARGET <SYM>
mov    0x6f8(%r15),%rax
cmp    $0x7f,%rax
ja TARGET <SYM>
mov    0x4f0(%r15,%rax,4),%eax
cmp    %ebx,%eax
jae TARGET <SYM>
mov    0x918(%r15),%rax
mov    0x10(%rax),%ecx
inc    %ecx
cmp    $0x400,%ecx
jae TARGET <SYM>
mov    %ecx,0x10(%rax)
jmp TARGET <SYM>
movl   $0x0,0x10(%rax)
mov    (%rax),%rdi
mov    0x8(%rax),%rax
call   *0x18(%rax)
cmp    $0x2,%al
jne TARGET <SYM>
lea    0x10(%rsp),%rdi
mov    %r15,%rsi
mov    %ebx,%edx
call   *0x3470e7(%rip)
movzbl 0x10(%rsp),%eax
cmp    $0xff,%al
jne TARGET <SYM>
cmpl   $0x1,0x14(%rsp)
jne TARGET <SYM>
mov    0x18(%rsp),%eax
jmp TARGET <SYM>
xor    %ebp,%ebp
mov    $0x2,%eax
sub    %ebp,%eax
mov    0x70(%rsp),%rcx
mov    %eax,0x58(%rcx)
mov    %r12d,0x5c(%rcx)
mov    %ebp,0x4(%r14)
mov    %r12d,0x8(%r14)
movb   $0xff,(%r14)
jmp TARGET <SYM>
cmpb   $0x1,0x912(%r15)
jne TARGET <SYM>
mov    0x6f8(%r15),%rax
cmp    $0x7f,%rax
ja TARGET <SYM>
mov    0x4f0(%r15,%rax,4),%eax
cmp    %ebx,%eax
jae TARGET <SYM>
nopw   0x0(%rax,%rax,1)
mov    0x918(%r15),%rax
mov    0x10(%rax),%ecx
inc    %ecx
cmp    $0x400,%ecx
jae TARGET <SYM>
mov    %ecx,0x10(%rax)
jmp TARGET <SYM>
nopl   0x0(%rax)
movl   $0x0,0x10(%rax)
mov    (%rax),%rdi
mov    0x8(%rax),%rax
call   *0x18(%rax)
cmp    $0x2,%al
jne TARGET <SYM>
lea    0x10(%rsp),%rdi
mov    %r15,%rsi
mov    %ebx,%edx
call   *0x347027(%rip)
movzbl 0x10(%rsp),%eax
cmp    $0xff,%al
jne TARGET <SYM>
mov    0x18(%rsp),%eax
cmp    %r12d,%eax
mov    %r12d,%ecx
cmovb  %eax,%ecx
test   $0x1,%bpl
cmove  %eax,%ecx
cmpb   $0x0,0x14(%rsp)
mov    $0x1,%eax
cmovne %eax,%ebp
cmovne %ecx,%r12d
add    $0x990,%r15
add    $0xfffffffffffff670,%r13
jne TARGET <SYM>
jmp TARGET <SYM>
cmp    %r12d,%eax
cmovb  %eax,%r12d
test   $0x1,%bpl
cmove  %eax,%r12d
mov    $0x1,%ebp
add    $0x990,%r15
add    $0xfffffffffffff670,%r13
jne TARGET <SYM>
jmp TARGET <SYM>
mov    %al,0x11(%rsp)
mov    $0xc,%al
movzbl 0x13(%rsp),%ecx
mov    0x68(%rsp),%r14
jmp TARGET <SYM>
movl   $0x2,0x58(%r15)
movzbl 0x13(%rsp),%ecx
mov    %cl,0x3(%r14)
movzwl 0x11(%rsp),%ecx
mov    %cx,0x1(%r14)
mov    0x14(%rsp),%ecx
mov    0x18(%rsp),%rdx
movsd  0x20(%rsp),%xmm0
movaps 0x40(%rsp),%xmm1
movaps %xmm1,0x30(%r14)
movaps 0x30(%rsp),%xmm1
movaps %xmm1,0x20(%r14)
mov    0x28(%rsp),%rsi
mov    %al,(%r14)
mov    %ecx,0x4(%r14)
mov    %rdx,0x8(%r14)
movsd  %xmm0,0x10(%r14)
mov    %rsi,0x18(%r14)
jmp TARGET <SYM>
mov    %al,0x11(%rsp)
mov    $0xc,%al
movzbl 0x13(%rsp),%ecx
mov    %cl,0x3(%r14)
movzwl 0x11(%rsp),%ecx
mov    %cx,0x1(%r14)
movups 0x1c(%rsp),%xmm0
movups 0x2c(%rsp),%xmm1
movups 0x3c(%rsp),%xmm2
movups %xmm0,0xc(%r14)
movups %xmm1,0x1c(%r14)
movups %xmm2,0x2c(%r14)
mov    0x4c(%rsp),%ecx
mov    %ecx,0x3c(%r14)
mov    0x14(%rsp),%rcx
mov    %al,(%r14)
mov    %rcx,0x4(%r14)
mov    %r14,%rax
add    $0x88,%rsp
pop    %rbx
pop    %r12
pop    %r13
pop    %r14
pop    %r15
pop    %rbp
ret
movl   $0x1,0x58(%r15)
mov    %ebp,0x5c(%r15)
movl   $0x1,0x4(%r14)
mov    %ebp,0x8(%r14)
jmp TARGET <SYM>
