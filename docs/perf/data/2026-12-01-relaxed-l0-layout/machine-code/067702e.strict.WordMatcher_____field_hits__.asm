push   %rbp
push   %r15
push   %r14
push   %r13
push   %r12
push   %rbx
sub    $0x88,%rsp
mov    %rdi,%r14
mov    0x48(%rsi),%r9
mov    0x50(%rsi),%r8
test   %r8,%r8
je TARGET <SYM>
lea    0x0(,%r8,4),%rax
lea    (%rax,%rax,2),%rdi
lea    -0xc(%rdi),%rcx
movabs $0xaaaaaaaaaaaaaaab,%rdx
mov    %rcx,%rax
mul    %rdx
shr    $0x3,%edx
inc    %edx
mov    %r9,%rax
and    $0x7,%edx
je TARGET <SYM>
shl    $0x2,%edx
lea    (%rdx,%rdx,2),%rdx
mov    %r9,%rax
nopl   0x0(%rax)
movl   $0x0,(%rax)
add    $0xc,%rax
add    $0xfffffffffffffff4,%rdx
jne TARGET <SYM>
cmp    $0x54,%rcx
jb TARGET <SYM>
add    %r9,%rdi
nopl   0x0(%rax)
movl   $0x0,(%rax)
movl   $0x0,0xc(%rax)
movl   $0x0,0x18(%rax)
movl   $0x0,0x24(%rax)
movl   $0x0,0x30(%rax)
movl   $0x0,0x3c(%rax)
movl   $0x0,0x48(%rax)
movl   $0x0,0x54(%rax)
add    $0x60,%rax
cmp    %rdi,%rax
jne TARGET <SYM>
cmpl   $0x1,0x58(%rsi)
jne TARGET <SYM>
mov    %r9,0x28(%rsp)
mov    0x38(%rsi),%rax
test   %rax,%rax
je TARGET <SYM>
mov    0x5c(%rsi),%edx
mov    0x30(%rsi),%rbp
imul   $0x990,%rax,%rbx
xor    %r15d,%r15d
mov    %r14,0x10(%rsp)
mov    %r8,0x20(%rsp)
jmp TARGET <SYM>
mov    %r9,0x8(%r14)
jmp TARGET <SYM>
lea    (%rcx,%rcx,2),%rcx
mov    0x28(%rsp),%rsi
movl   $0x1,(%rsi,%rcx,4)
mov    %edi,0x4(%rsi,%rcx,4)
mov    %al,0x8(%rsi,%rcx,4)
cs nopw 0x0(%rax,%rax,1)
add    $0x990,%r15
cmp    %r15,%rbx
je TARGET <SYM>
cmpb   $0x1,0x912(%rbp,%r15,1)
jne TARGET <SYM>
mov    0x6f8(%rbp,%r15,1),%rax
cmp    $0x7f,%rax
ja TARGET <SYM>
lea    0x0(,%rax,4),%rax
add    %rbp,%rax
cmp    %edx,0x4f0(%r15,%rax,1)
jne TARGET <SYM>
mov    %rdx,%r12
lea    (%r15,%rbp,1),%rsi
lea    0x30(%rsp),%rdi
call TARGET <SYM>
movzbl 0x30(%rsp),%eax
cmp    $0xff,%al
jne TARGET <SYM>
mov    0x6f8(%rbp,%r15,1),%rax
xor    %edi,%edi
cmp    $0x7f,%rax
ja TARGET <SYM>
lea    0x0(,%rax,4),%rax
add    %rbp,%rax
mov    0x700(%r15,%rax,1),%edi
cmpb   $0xfe,0x97c(%rbp,%r15,1)
mov    %r12,%rdx
jne TARGET <SYM>
xor    %eax,%eax
mov    0x20(%rsp),%r8
mov    0x980(%rbp,%r15,1),%rcx
cmp    %r8,%rcx
jae TARGET <SYM>
jmp TARGET <SYM>
xor    %r13d,%r13d
cmpb   $0x1,0x912(%rbp,%r15,1)
jne TARGET <SYM>
cmpb   $0x0,0x4e0(%rbp,%r15,1)
je TARGET <SYM>
cmpb   $0x0,0x0(%rbp,%r15,1)
je TARGET <SYM>
mov    0x4e4(%rbp,%r15,1),%eax
cmp    %rax,0x2e0(%rbp,%r15,1)
jbe TARGET <SYM>
mov    0x2d8(%rbp,%r15,1),%rcx
lea    (%rax,%rax,4),%rax
lea    (%rcx,%rax,8),%rax
add    $0x20,%rax
jmp TARGET <SYM>
mov    0x6f0(%rbp,%r15,1),%rax
dec    %rax
cmp    $0x80,%rax
jae TARGET <SYM>
lea    (%r15,%rbp,1),%rax
add    $0x70,%rax
movzbl (%rax),%eax
mov    %al,0x7(%rsp)
mov    $0x1,%r13b
jmp TARGET <SYM>
xor    %r13d,%r13d
lea    (%r15,%rbp,1),%rsi
add    $0x920,%rsi
mov    0x988(%rbp,%r15,1),%eax
mov    %eax,0x1c(%rsp)
mov    0x928(%rbp,%r15,1),%rax
test   %rax,%rax
je TARGET <SYM>
mov    %rdx,%rcx
sub    (%rsi),%rcx
jb TARGET <SYM>
cmp    0x20(%rax),%rcx
jae TARGET <SYM>
mov    0x18(%rax),%rax
movzbl (%rax,%rcx,1),%eax
jmp TARGET <SYM>
mov    %edi,%r14d
lea    0x30(%rsp),%rdi
call   *0x398b89(%rip)
movzbl 0x30(%rsp),%ecx
movzbl 0x31(%rsp),%eax
cmp    $0xff,%cl
jne TARGET <SYM>
mov    %r12,%rdx
mov    %r14d,%edi
cmp    %al,0x7(%rsp)
seta   %cl
test   %cl,%r13b
mov    0x20(%rsp),%r8
jne TARGET <SYM>
mov    0x10(%rsp),%r14
mov    0x980(%rbp,%r15,1),%rcx
cmp    %r8,%rcx
jae TARGET <SYM>
jmp TARGET <SYM>
mov    0x28(%rsp),%rax
mov    %rax,0x8(%r14)
mov    %r8,0x10(%r14)
movb   $0xff,(%r14)
add    $0x88,%rsp
pop    %rbx
pop    %r12
pop    %r13
pop    %r14
pop    %r15
pop    %rbp
ret
movzbl 0x33(%rsp),%ecx
mov    %cl,0x3(%r14)
movzwl 0x31(%rsp),%ecx
mov    %cx,0x1(%r14)
mov    0x34(%rsp),%ecx
movups 0x48(%rsp),%xmm0
movups %xmm0,0x18(%r14)
movups 0x58(%rsp),%xmm0
movups %xmm0,0x28(%r14)
mov    0x68(%rsp),%rdx
mov    %rdx,0x38(%r14)
movups 0x38(%rsp),%xmm0
movups %xmm0,0x8(%r14)
movb   $0x2,0x912(%rbp,%r15,1)
mov    %al,(%r14)
mov    %ecx,0x4(%r14)
jmp TARGET <SYM>
mov    $0x2a,%r9d
mov    $0x11,%sil
mov    $0x1,%cl
mov    $0x6,%al
mov    0x10(%rsp),%r8
lea    -0x2e5b75(%rip),%r10
mov    0x1c(%rsp),%r11d
jmp TARGET <SYM>
movzwl 0x32(%rsp),%edi
mov    0x34(%rsp),%r11d
mov    0x38(%rsp),%rdx
movzbl 0x40(%rsp),%esi
mov    0x41(%rsp),%r8d
mov    %r8d,0x8(%rsp)
mov    0x44(%rsp),%r8d
mov    %r8d,0xb(%rsp)
mov    0x48(%rsp),%r10
mov    0x50(%rsp),%r9
movups 0x58(%rsp),%xmm0
movaps %xmm0,0x70(%rsp)
mov    0x68(%rsp),%r8
mov    %r8,0x80(%rsp)
mov    0x10(%rsp),%r8
mov    %di,0x2(%r8)
mov    %r11d,0x4(%r8)
mov    %rdx,0x8(%r8)
mov    %sil,0x10(%r8)
mov    0x8(%rsp),%esi
mov    0xb(%rsp),%edi
mov    %esi,0x11(%r8)
mov    %edi,0x14(%r8)
mov    %r10,0x18(%r8)
mov    %r9,0x20(%r8)
movaps 0x70(%rsp),%xmm0
movups %xmm0,0x28(%r8)
mov    0x80(%rsp),%rdx
mov    %rdx,0x38(%r8)
mov    %cl,(%r8)
mov    %al,0x1(%r8)
jmp TARGET <SYM>
