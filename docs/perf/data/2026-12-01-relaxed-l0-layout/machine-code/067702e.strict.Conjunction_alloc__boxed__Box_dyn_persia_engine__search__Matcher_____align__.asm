push   %rbp
push   %r15
push   %r14
push   %r13
push   %r12
push   %rbx
sub    $0x48,%rsp
mov    %rdi,%rbx
test   %rdx,%rdx
je TARGET <SYM>
mov    %rdx,%r15
mov    %rsi,%r14
shl    $0x4,%r15
cmp    $0x10,%r15
jne TARGET <SYM>
mov    (%r14),%rsi
mov    0x8(%r14),%rax
mov    %rsp,%rdi
mov    %ecx,%edx
call   *0x30(%rax)
movzbl (%rsp),%eax
cmp    $0xff,%al
jne TARGET <SYM>
cmpb   $0x0,0x4(%rsp)
je TARGET <SYM>
mov    0x8(%rsp),%ebp
movl   $0x1,0x4(%rbx)
mov    %ebp,0x8(%rbx)
jmp TARGET <SYM>
mov    (%r14),%rsi
mov    0x8(%r14),%rax
mov    %rsp,%rdi
mov    %ecx,%edx
call   *0x30(%rax)
movzbl (%rsp),%eax
cmp    $0xff,%al
je TARGET <SYM>
movzbl 0x3(%rsp),%ecx
mov    %cl,0x3(%rbx)
movzwl 0x1(%rsp),%ecx
mov    %cx,0x1(%rbx)
movups 0xc(%rsp),%xmm0
movups 0x1c(%rsp),%xmm1
movups 0x2c(%rsp),%xmm2
movups %xmm0,0xc(%rbx)
movups %xmm1,0x1c(%rbx)
movups %xmm2,0x2c(%rbx)
mov    0x3c(%rsp),%ecx
mov    %ecx,0x3c(%rbx)
mov    0x4(%rsp),%rcx
mov    %al,(%rbx)
mov    %rcx,0x4(%rbx)
jmp TARGET <SYM>
add    %r14,%r15
lea    0x10(%r14),%r13
mov    %rsp,%r12
cmpl   $0x1,0x4(%rsp)
jne TARGET <SYM>
mov    0x8(%rsp),%ebp
nopl   0x0(%rax,%rax,1)
mov    0x0(%r13),%rsi
mov    0x8(%r13),%rax
mov    %r12,%rdi
mov    %ebp,%edx
call   *0x30(%rax)
movzbl (%rsp),%eax
cmp    $0xff,%al
jne TARGET <SYM>
cmpl   $0x1,0x4(%rsp)
jne TARGET <SYM>
mov    0x8(%rsp),%edx
cmp    %ebp,%edx
ja TARGET <SYM>
add    $0x10,%r13
cmp    %r15,%r13
jne TARGET <SYM>
jmp TARGET <SYM>
mov    (%r14),%rsi
mov    0x8(%r14),%rax
mov    %r12,%rdi
call   *0x30(%rax)
movzbl (%rsp),%eax
cmp    $0xff,%al
lea    0x10(%r14),%r13
je TARGET <SYM>
jmp TARGET <SYM>
movl   $0x0,0x4(%rbx)
movb   $0xff,(%rbx)
add    $0x48,%rsp
pop    %rbx
pop    %r12
pop    %r13
pop    %r14
pop    %r15
pop    %rbp
ret
