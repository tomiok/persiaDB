push   %rbp
push   %r15
push   %r14
push   %r13
push   %r12
push   %rbx
sub    $0x88,%rsp
mov    %edx,%ebp
mov    %rsi,%r14
mov    %rdi,%rbx
movzbl 0x912(%rsi),%edx
test   %edx,%edx
je TARGET <SYM>
cmp    $0x1,%edx
jne TARGET <SYM>
mov    0x6f8(%r14),%rax
cmp    $0x80,%rax
jae TARGET <SYM>
mov    0x4f0(%r14,%rax,4),%eax
cmp    %ebp,%eax
jae TARGET <SYM>
movzbl 0x4e0(%r14),%ecx
mov    0x4e4(%r14),%eax
xor    %esi,%esi
test   $0x1,%cl
mov    $0x0,%r15d
cmovne %eax,%r15d
cmp    $0x1,%dl
cmovne %esi,%r15d
cmpq   $0x0,(%r14)
je TARGET <SYM>
cmp    0x90c(%r14),%r15d
jae TARGET <SYM>
lea    0x69(%rsp),%r13
lea    0x40(%rsp),%r12
xchg   %ax,%ax
mov    %r12,%rdi
mov    %r14,%rsi
mov    %r15d,%edx
call TARGET <SYM>
movzbl 0x40(%rsp),%eax
cmp    $0xff,%al
jne TARGET <SYM>
cmp    %ebp,0x60(%rsp)
jae TARGET <SYM>
inc    %r15d
cmp    0x90c(%r14),%r15d
jb TARGET <SYM>
jmp TARGET <SYM>
movl   $0x1,0x4(%rsp)
mov    %eax,0x8(%rsp)
jmp TARGET <SYM>
mov    0x41(%rsp),%ecx
mov    0x44(%rsp),%edx
mov    %edx,0x4(%rsp)
mov    %ecx,0x1(%rsp)
movups 0x58(%rsp),%xmm0
movzbl 0x68(%rsp),%ecx
movups 0x0(%r13),%xmm1
movups %xmm1,0x29(%rsp)
mov    0xf(%r13),%rdx
mov    %rdx,0x38(%rsp)
movups 0x48(%rsp),%xmm1
mov    %al,(%rsp)
movups %xmm1,0x8(%rsp)
movups %xmm0,0x18(%rsp)
mov    %cl,0x28(%rsp)
cmpb   $0xff,(%rsp)
jne TARGET <SYM>
jmp TARGET <SYM>
cmp    0x90c(%r14),%r15d
jae TARGET <SYM>
movzbl 0x912(%r14),%edx
movzbl 0x4e0(%r14),%ecx
mov    0x4e4(%r14),%eax
cmp    $0x1,%dl
sete   %dl
cmp    %r15d,%eax
sete   %sil
and    %cl,%dl
and    %sil,%dl
or     %dl,%cl
test   %dl,%dl
je TARGET <SYM>
mov    0x6f8(%r14),%r12
test   $0x1,%cl
jne TARGET <SYM>
jmp TARGET <SYM>
movb   $0x2,0x912(%r14)
movl   $0x0,0x4(%rsp)
movb   $0xff,(%rsp)
movzbl (%rsp),%eax
movzwl 0x1(%rsp),%ecx
movzbl 0x3(%rsp),%edx
mov    0x4(%rsp),%esi
mov    0x8(%rsp),%edi
mov    0xc(%rsp),%r8d
movaps 0x10(%rsp),%xmm0
movaps 0x20(%rsp),%xmm1
movaps 0x30(%rsp),%xmm2
movaps %xmm2,0x30(%rbx)
movaps %xmm1,0x20(%rbx)
movaps %xmm0,0x10(%rbx)
mov    %al,(%rbx)
mov    %cx,0x1(%rbx)
mov    %dl,0x3(%rbx)
mov    %esi,0x4(%rbx)
mov    %edi,0x8(%rbx)
mov    %r8d,0xc(%rbx)
mov    %rbx,%rax
add    $0x88,%rsp
pop    %rbx
pop    %r12
pop    %r13
pop    %r14
pop    %r15
pop    %rbp
ret
xor    %r12d,%r12d
test   $0x1,%cl
je TARGET <SYM>
cmp    %r15d,%eax
je TARGET <SYM>
lea    0x40(%rsp),%rdi
mov    %r14,%rsi
mov    %r15d,%edx
call TARGET <SYM>
cmpb   $0xff,0x40(%rsp)
je TARGET <SYM>
movaps 0x40(%rsp),%xmm0
movaps 0x50(%rsp),%xmm1
movaps 0x60(%rsp),%xmm2
movaps 0x70(%rsp),%xmm3
movaps %xmm3,0x30(%rsp)
movaps %xmm2,0x20(%rsp)
movaps %xmm1,0x10(%rsp)
movaps %xmm0,(%rsp)
cmpb   $0xff,(%rsp)
jne TARGET <SYM>
jmp TARGET <SYM>
mov    0x6f0(%r14),%rax
lea    0x4f0(%r14),%rcx
xor    %esi,%esi
cmp    $0x81,%rax
mov    $0x4,%edi
cmovb  %rcx,%rdi
cmovb  %rax,%rsi
mov    %r12,%rdx
mov    %ebp,%ecx
call   *0x3e0216(%rip)
cmpl   $0x1,0x4e0(%r14)
jne TARGET <SYM>
cmp    %r15d,0x4e4(%r14)
jne TARGET <SYM>
cmp    0x6f0(%r14),%rax
jae TARGET <SYM>
mov    %rax,0x6f8(%r14)
movb   $0x1,0x912(%r14)
cmp    $0x80,%rax
jae TARGET <SYM>
mov    0x4f0(%r14,%rax,4),%ebp
mov    0x900(%r14),%rcx
mov    $0x1,%r15d
test   %rcx,%rcx
je TARGET <SYM>
mov    0x10(%rcx),%rax
test   %rax,%rax
je TARGET <SYM>
mov    0x8(%rcx),%rdi
mov    %ebp,%ecx
shr    $0x10,%ecx
cmp    $0x1,%rax
jne TARGET <SYM>
cmp    %cx,0x20(%rdi)
jne TARGET <SYM>
jmp TARGET <SYM>
mov    %rax,%r12
lea    0x40(%rsp),%rdi
mov    %r14,%rsi
mov    %r15d,%edx
call TARGET <SYM>
movzbl 0x40(%rsp),%eax
cmp    $0xff,%al
je TARGET <SYM>
movzbl 0x43(%rsp),%ecx
mov    %cl,0x3(%rsp)
movzwl 0x41(%rsp),%ecx
mov    %cx,0x1(%rsp)
movups 0x4c(%rsp),%xmm0
movups %xmm0,0xc(%rsp)
movups 0x5c(%rsp),%xmm0
movups %xmm0,0x1c(%rsp)
movups 0x6c(%rsp),%xmm0
movups %xmm0,0x2c(%rsp)
mov    0x7c(%rsp),%ecx
mov    %ecx,0x3c(%rsp)
mov    0x44(%rsp),%rcx
mov    %al,(%rsp)
mov    %rcx,0x4(%rsp)
movb   $0x2,0x912(%r14)
jmp TARGET <SYM>
mov    %r12,%rax
cmp    0x6f0(%r14),%rax
jb TARGET <SYM>
movb   $0x2,0x912(%r14)
xor    %r15d,%r15d
mov    %r15d,0x4(%rsp)
mov    %ebp,0x8(%rsp)
jmp TARGET <SYM>
xor    %edx,%edx
mov    %rdx,%rsi
mov    %rax,%r8
shr    $1,%r8
add    %r8,%rdx
lea    (%rdx,%rdx,4),%r9
cmp    %cx,0x20(%rdi,%r9,8)
cmova  %rsi,%rdx
sub    %r8,%rax
cmp    $0x1,%rax
ja TARGET <SYM>
lea    (%rdx,%rdx,4),%rax
cmp    %cx,0x20(%rdi,%rax,8)
jne TARGET <SYM>
lea    (%rdi,%rax,8),%rdi
mov    %ebp,%esi
call   *0x3df312(%rip)
test   %al,%al
je TARGET <SYM>
mov    %rsp,%rdi
mov    %r14,%rsi
call TARGET <SYM>
cmpb   $0xff,(%rsp)
jne TARGET <SYM>
jmp TARGET <SYM>
