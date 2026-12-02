push   %rbp
push   %r15
push   %r14
push   %r13
push   %r12
push   %rbx
sub    $0xf8,%rsp
mov    %rsi,%r11
mov    %rdi,%r13
mov    %edx,%ecx
mov    0x2e0(%rsi),%r12
cmp    %rcx,%r12
jbe TARGET <SYM>
mov    0x2d8(%r11),%rax
lea    (%rcx,%rcx,4),%rcx
mov    0x20(%rax,%rcx,8),%rdx
mov    %rdx,0x28(%r13)
movups (%rax,%rcx,8),%xmm0
movups 0x10(%rax,%rcx,8),%xmm1
movups %xmm1,0x18(%r13)
movups %xmm0,0x8(%r13)
movb   $0xff,0x0(%r13)
jmp TARGET <SYM>
lea    0x3f0(%r11),%rsi
mov    0x3e138c(%rip),%rbx
mov    0x3e1395(%rip),%r15
mov    %eax,0x14(%rsp)
mov    %r11,0x20(%rsp)
mov    %r13,0x18(%rsp)
mov    %rcx,0x88(%rsp)
mov    0x14(%rsp),%r10d
cmpl   $0x1,(%r11)
mov    %r10d,0x74(%rsp)
jne TARGET <SYM>
mov    0x8(%r11),%r8
mov    $0xffffffff,%eax
cmp    %rax,%r12
mov    $0xffffffff,%ebp
cmovb  %r12,%rbp
cmp    %ebp,0x90c(%r11)
jbe TARGET <SYM>
shl    $0x3,%r12
lea    (%r12,%r12,4),%rdx
mov    0x300(%r11),%rdi
mov    $0x1,%al
add    %r8,%rdx
jb TARGET <SYM>
mov    $0x4,%r12b
mov    $0xffffffff,%r14d
mov    $0x22,%ecx
mov    $0x11,%r9d
cmp    $0xffffffffffffffff,%rdi
je TARGET <SYM>
cmpq   $0xffffffffffffffff,(%rsi)
je TARGET <SYM>
mov    %rbp,0x38(%rsp)
mov    %rbx,%rbp
mov    0x450(%r11),%ebx
movzbl 0x454(%r11),%r14d
mov    %rdx,%rcx
add    $0x28,%rcx
mov    $0xffffffffffffffff,%rax
cmovb  %rax,%rcx
lea    0x90(%rsp),%rdi
mov    %rdx,0x28(%rsp)
call TARGET <SYM>
movzbl 0x90(%rsp),%eax
cmp    $0xff,%al
jne TARGET <SYM>
lea    0x98(%rsp),%rax
movups (%rax),%xmm0
movups 0x10(%rax),%xmm1
movaps %xmm1,0xe0(%rsp)
movaps %xmm0,0xd0(%rsp)
lea    0x40(%rsp),%r12
mov    %r12,%rdi
lea    0xd0(%rsp),%r13
mov    %r13,%rsi
call   *%rbp
mov    0x40(%rsp),%edi
mov    0x44(%rsp),%eax
mov    %rax,0x80(%rsp)
cmp    $0xffffffff,%edi
jne TARGET <SYM>
mov    %ebx,0x34(%rsp)
mov    %r14b,0x7(%rsp)
mov    %r12,%rdi
mov    %r13,%rsi
call   *%rbp
mov    0x40(%rsp),%edi
mov    0x44(%rsp),%eax
mov    %rax,0x78(%rsp)
cmp    $0xffffffff,%edi
jne TARGET <SYM>
mov    %r12,%rdi
mov    %r13,%rsi
call   *%r15
mov    0x40(%rsp),%edi
cmp    $0xffffffff,%edi
jne TARGET <SYM>
mov    %rbp,%r14
mov    0x48(%rsp),%rbx
mov    %r12,%rdi
mov    %r13,%rsi
call   *%r15
mov    0x40(%rsp),%edi
cmp    $0xffffffff,%edi
jne TARGET <SYM>
mov    %r15,%rax
mov    0x48(%rsp),%r15
mov    %r12,%rdi
mov    %r13,%rsi
call   *%rax
mov    0x40(%rsp),%edi
cmp    $0xffffffff,%edi
jne TARGET <SYM>
mov    0x48(%rsp),%rbp
mov    %r12,%rdi
mov    %r13,%rsi
call   *0x3e0c6e(%rip)
mov    0x40(%rsp),%edi
movzbl 0x44(%rsp),%eax
mov    %eax,0x14(%rsp)
cmp    $0xffffffff,%edi
jne TARGET <SYM>
mov    $0x7,%edx
mov    %r12,%rdi
mov    %r13,%rsi
call   *0x3e0c4f(%rip)
mov    0x40(%rsp),%edi
cmp    $0xffffffff,%edi
jne TARGET <SYM>
mov    0x20(%rsp),%r11
mov    0x10(%r11),%rcx
mov    $0x1,%eax
test   %rcx,%rcx
je TARGET <SYM>
mov    0x20(%r11),%rax
mov    0x2e0(%r11),%r12
test   %r12,%r12
lea    0x3f0(%r11),%rsi
mov    %rbx,%r13
je TARGET <SYM>
mov    0x2d8(%r11),%r8
lea    (%r12,%r12,4),%rdi
lea    (%r8,%rdi,8),%rdx
mov    -0x28(%r8,%rdi,8),%rdi
test   %rcx,%rcx
mov    %r14,%rbx
je TARGET <SYM>
cmp    %rdi,%r13
jbe TARGET <SYM>
cmp    -0x18(%rdx),%rbp
jbe TARGET <SYM>
cmp    -0x20(%rdx),%r15
ja TARGET <SYM>
jmp TARGET <SYM>
data16 cs nopw 0x0(%rax,%rax,1)
test   %cl,%cl
mov    %r14,%rbx
je TARGET <SYM>
mov    0x18(%r11),%rdx
jmp TARGET <SYM>
cmp    %rdi,%r13
jbe TARGET <SYM>
cmp    -0x20(%rdx),%r15
ja TARGET <SYM>
jmp TARGET <SYM>
xor    %edx,%edx
cmp    %rdx,%rbp
jne TARGET <SYM>
cmp    0x38(%r11),%r13
jne TARGET <SYM>
cmp    0x48(%r11),%r15
jne TARGET <SYM>
test   %rbp,%rbp
sete   %dl
or     %cl,%dl
je TARGET <SYM>
cmp    0x40(%r11),%r13
jae TARGET <SYM>
cmp    %rax,%rbp
jae TARGET <SYM>
cmp    0x50(%r11),%r15
jae TARGET <SYM>
mov    0x68(%r11),%eax
mov    0x38(%rsp),%rcx
shl    $0x7,%rcx
sub    %rcx,%rax
mov    $0x0,%ecx
cmovb  %rcx,%rax
cmp    $0x80,%rax
jb TARGET <SYM>
mov    $0x80,%eax
mov    0x2d8(%r11),%rdx
test   %r12,%r12
je TARGET <SYM>
lea    (%r12,%r12,4),%r8
lea    (%rdx,%r8,8),%rdi
add    $0xffffffffffffffd8,%rdi
mov    $0x0,%ecx
test   %rdi,%rdi
mov    0x80(%rsp),%rdi
je TARGET <SYM>
lea    (%rdx,%r8,8),%rcx
mov    -0x10(%rcx),%ecx
inc    %rcx
sub    $0x1,%rax
jae TARGET <SYM>
xor    %eax,%eax
mov    0x78(%rsp),%r8
add    %rax,%rcx
cmp    %rdi,%rcx
ja TARGET <SYM>
cmp    0x908(%r11),%edi
jae TARGET <SYM>
lea    -0x1(%r8),%eax
cmp    0x6c(%r11),%eax
jae TARGET <SYM>
mov    0x14(%rsp),%eax
cmp    0x70(%r11),%al
jb TARGET <SYM>
cmpb   $0x0,0x14(%rsp)
je TARGET <SYM>
cmpb   $0x0,0x910(%r11)
jne TARGET <SYM>
lea    0x2d0(%r11),%rax
cmp    %r12,(%rax)
je TARGET <SYM>
mov    0x88(%rsp),%rcx
shl    $0x20,%r8
or     %rdi,%r8
lea    (%r12,%r12,4),%rax
mov    %r13,(%rdx,%rax,8)
mov    %r15,0x8(%rdx,%rax,8)
shr    $0x8,%r15
mov    %rbp,0x10(%rdx,%rax,8)
mov    %r8,0x18(%rdx,%rax,8)
mov    0x14(%rsp),%edi
mov    %dil,0x20(%rdx,%rax,8)
movb   $0x0,0x27(%rdx,%rax,8)
movw   $0x0,0x25(%rdx,%rax,8)
movl   $0x0,0x21(%rdx,%rax,8)
inc    %r12
mov    %r12,0x2e0(%r11)
mov    %r15,0x8(%rsp)
cmp    %rcx,%r12
mov    0x18(%rsp),%r13
mov    0x3e0fab(%rip),%r15
jbe TARGET <SYM>
jmp TARGET <SYM>
xor    %ecx,%ecx
mov    0x80(%rsp),%rdi
sub    $0x1,%rax
jb TARGET <SYM>
jmp TARGET <SYM>
lea    (%r12,%r12,1),%r14
cmp    $0x5,%r14
mov    $0x4,%eax
cmovb  %rax,%r14
mov    $0x8,%r8d
mov    $0x28,%r9d
lea    0x90(%rsp),%rdi
mov    %r12,%rsi
mov    %r14,%rcx
call TARGET <SYM>
cmpl   $0x1,0x90(%rsp)
je TARGET <SYM>
mov    0x98(%rsp),%rdx
mov    0x20(%rsp),%r11
mov    %rdx,0x2d8(%r11)
mov    %r14,0x2d0(%r11)
mov    0x2e0(%r11),%r12
cmp    %r14,%r12
jne TARGET <SYM>
lea    0x2d0(%r11),%rdi
call   *0x3e0d35(%rip)
mov    0x20(%rsp),%r11
mov    0x2d8(%r11),%rdx
lea    0x3f0(%r11),%rsi
mov    0x88(%rsp),%rcx
mov    0x80(%rsp),%rdi
mov    0x78(%rsp),%r8
jmp TARGET <SYM>
mov    0x44(%rsp),%edx
mov    0x48(%rsp),%rcx
mov    0x50(%rsp),%r11
mov    0x58(%rsp),%rsi
mov    0x60(%rsp),%r9d
mov    0x64(%rsp),%r8d
mov    0x68(%rsp),%rax
mov    %rax,0x38(%rsp)
mov    %edx,0x14(%rsp)
mov    %edx,%eax
shr    $0x8,%eax
jmp TARGET <SYM>
mov    $0x1,%al
mov    %r11,%rdx
lea    -0x2a2049(%rip),%r11
mov    $0x11,%ecx
cmpq   $0xffffffffffffffff,0x300(%rdx)
je TARGET <SYM>
cmpq   $0xffffffffffffffff,(%rsi)
mov    0x18(%rsp),%r13
je TARGET <SYM>
mov    0x20(%rsp),%rdx
movzbl 0x454(%rdx),%r12d
mov    0x450(%rdx),%r14d
jmp TARGET <SYM>
mov    $0x1,%al
mov    %r11,%rdx
lea    -0x2a2138(%rip),%r11
mov    $0x14,%ecx
mov    $0x11,%r9d
cmpq   $0xffffffffffffffff,0x300(%rdx)
je TARGET <SYM>
cmpq   $0xffffffffffffffff,(%rsi)
je TARGET <SYM>
mov    0x20(%rsp),%rdx
movzbl 0x454(%rdx),%r12d
mov    0x450(%rdx),%r14d
jmp TARGET <SYM>
mov    $0x1,%al
mov    %r11,%rdx
lea    -0x2a2068(%rip),%r11
mov    $0x1a,%ecx
mov    $0x11,%r9d
cmpq   $0xffffffffffffffff,0x300(%rdx)
je TARGET <SYM>
cmpq   $0xffffffffffffffff,(%rsi)
je TARGET <SYM>
mov    0x20(%rsp),%rdx
movzbl 0x454(%rdx),%r12d
mov    0x450(%rdx),%r14d
jmp TARGET <SYM>
xor    %r8d,%r8d
lea    -0x2a2607(%rip),%r11
mov    0x8(%rsp),%rbx
xor    %r15d,%r15d
jmp TARGET <SYM>
movzbl 0xb8(%rsp),%ecx
mov    %ecx,0x74(%rsp)
movzbl 0xbf(%rsp),%ecx
shl    $0x10,%ecx
movzwl 0xbd(%rsp),%edx
or     %ecx,%edx
shl    $0x20,%rdx
mov    0xb9(%rsp),%r15d
or     %rdx,%r15
mov    0xc0(%rsp),%rcx
mov    %rcx,0x38(%rsp)
mov    0xc8(%rsp),%rdi
movzbl 0x91(%rsp),%r12d
movzwl 0x92(%rsp),%r10d
mov    0x94(%rsp),%r14d
mov    0x98(%rsp),%rdx
mov    0xa0(%rsp),%rcx
mov    %rcx,%rbx
shr    $0x8,%rbx
mov    0xa8(%rsp),%r11
mov    0xb0(%rsp),%rsi
movabs $0xffffffff00000000,%r8
and    %rsi,%r8
jmp TARGET <SYM>
mov    0x48(%rsp),%rcx
mov    0x50(%rsp),%r11
mov    0x58(%rsp),%rsi
mov    0x60(%rsp),%r9d
mov    0x64(%rsp),%r8d
mov    0x68(%rsp),%rax
mov    %rax,0x38(%rsp)
mov    0x80(%rsp),%rdx
mov    %edx,%eax
shr    $0x8,%eax
mov    %edx,0x14(%rsp)
mov    0x18(%rsp),%r13
mov    %r14d,%r12d
mov    %ebx,%r14d
mov    %r9d,0x74(%rsp)
shr    $0x8,%r9d
test   %edi,%edi
jne TARGET <SYM>
jmp TARGET <SYM>
mov    $0x1,%al
mov    %r11,%rdx
lea    -0x2a21db(%rip),%r11
mov    $0x11,%ecx
cmpq   $0xffffffffffffffff,0x300(%rdx)
je TARGET <SYM>
cmpq   $0xffffffffffffffff,(%rsi)
mov    0x18(%rsp),%r13
je TARGET <SYM>
mov    0x20(%rsp),%rdx
movzbl 0x454(%rdx),%r12d
mov    0x450(%rdx),%r14d
jmp TARGET <SYM>
mov    0x48(%rsp),%rcx
mov    0x50(%rsp),%r11
mov    0x58(%rsp),%rsi
mov    0x60(%rsp),%r9d
mov    0x64(%rsp),%r8d
mov    0x68(%rsp),%rax
mov    %rax,0x38(%rsp)
mov    0x78(%rsp),%rdx
mov    %edx,%eax
shr    $0x8,%eax
mov    %edx,0x14(%rsp)
movzbl 0x7(%rsp),%r12d
mov    0x34(%rsp),%r14d
mov    0x18(%rsp),%r13
mov    %r9d,0x74(%rsp)
shr    $0x8,%r9d
test   %edi,%edi
je TARGET <SYM>
shl    $0x8,%eax
movzbl 0x14(%rsp),%r10d
or     %eax,%r10d
mov    $0x2,%al
jmp TARGET <SYM>
movzbl 0x47(%rsp),%ecx
shl    $0x10,%ecx
movzwl 0x45(%rsp),%eax
or     %ecx,%eax
jmp TARGET <SYM>
mov    0x44(%rsp),%eax
mov    %eax,0x14(%rsp)
shr    $0x8,%eax
mov    0x48(%rsp),%rcx
mov    0x50(%rsp),%r11
mov    0x58(%rsp),%rsi
mov    0x60(%rsp),%r9d
mov    0x64(%rsp),%r8d
mov    0x68(%rsp),%rdx
mov    %rdx,0x38(%rsp)
mov    0x18(%rsp),%r13
movzbl 0x7(%rsp),%r12d
mov    0x34(%rsp),%r14d
mov    %r9d,0x74(%rsp)
shr    $0x8,%r9d
test   %edi,%edi
jne TARGET <SYM>
mov    %ecx,%edi
mov    %rcx,%r10
shr    $0x20,%r10
mov    $0x1,%al
xor    %ecx,%ecx
shl    $0x20,%r10
mov    %edi,%edx
or     %r10,%rdx
shl    $0x18,%r8
mov    %r9d,%r15d
or     %r8,%r15
mov    %rcx,%rbx
shr    $0x8,%rbx
movabs $0xffffffff00000000,%r8
and    %rsi,%r8
movzbl %cl,%r9d
mov    %esi,%ecx
or     %r8,%rcx
mov    %rdx,%r8
mov    0x38(%rsp),%rdx
shl    $0x8,%rbx
or     %r9,%rbx
mov    %al,0x0(%r13)
mov    %r12b,0x1(%r13)
mov    %r10w,0x2(%r13)
mov    %r14d,0x4(%r13)
mov    %r8,0x8(%r13)
mov    %rbx,0x10(%r13)
mov    %r11,0x18(%r13)
mov    %rcx,0x20(%r13)
mov    0x74(%rsp),%eax
mov    %al,0x28(%r13)
mov    %r15d,0x29(%r13)
mov    %r15,%rax
shr    $0x30,%rax
mov    %al,0x2f(%r13)
shr    $0x20,%r15
mov    %r15w,0x2d(%r13)
mov    %rdx,0x30(%r13)
mov    %rdi,0x38(%r13)
add    $0xf8,%rsp
pop    %rbx
pop    %r12
pop    %r13
pop    %r14
pop    %r15
pop    %rbp
ret
mov    $0x1,%al
mov    %r11,%rdx
lea    -0x2a23e5(%rip),%r11
mov    $0x11,%ecx
cmpq   $0xffffffffffffffff,0x300(%rdx)
je TARGET <SYM>
cmpq   $0xffffffffffffffff,(%rsi)
mov    0x18(%rsp),%r13
je TARGET <SYM>
mov    0x20(%rsp),%rdx
movzbl 0x454(%rdx),%r12d
mov    0x450(%rdx),%r14d
jmp TARGET <SYM>
mov    $0x1,%al
mov    %r11,%rdx
lea    -0x2a2450(%rip),%r11
mov    $0x11,%ecx
cmpq   $0xffffffffffffffff,0x300(%rdx)
je TARGET <SYM>
cmpq   $0xffffffffffffffff,(%rsi)
mov    0x18(%rsp),%r13
je TARGET <SYM>
mov    0x20(%rsp),%rdx
movzbl 0x454(%rdx),%r12d
mov    0x450(%rdx),%r14d
jmp TARGET <SYM>
mov    $0x1,%al
mov    %r11,%rdx
lea    -0x2a24b4(%rip),%r11
mov    $0x11,%ecx
cmpq   $0xffffffffffffffff,0x300(%rdx)
je TARGET <SYM>
cmpq   $0xffffffffffffffff,(%rsi)
mov    0x18(%rsp),%r13
je TARGET <SYM>
mov    0x20(%rsp),%rdx
movzbl 0x454(%rdx),%r12d
mov    0x450(%rdx),%r14d
jmp TARGET <SYM>
mov    $0x2,%r12b
mov    $0xffffffff,%r14d
xor    %r8d,%r8d
xor    %r15d,%r15d
mov    0x18(%rsp),%r13
jmp TARGET <SYM>
mov    $0x1,%al
mov    %r11,%rdx
lea    -0x2a2492(%rip),%r11
mov    $0x11,%ecx
cmpq   $0xffffffffffffffff,0x300(%rdx)
je TARGET <SYM>
cmpq   $0xffffffffffffffff,(%rsi)
mov    0x18(%rsp),%r13
je TARGET <SYM>
mov    0x20(%rsp),%rdx
movzbl 0x454(%rdx),%r12d
mov    0x450(%rdx),%r14d
jmp TARGET <SYM>
mov    $0x2,%r12b
mov    $0xffffffff,%r14d
jmp TARGET <SYM>
mov    $0x2,%r12b
mov    $0xffffffff,%r14d
xor    %r8d,%r8d
xor    %r15d,%r15d
mov    0x18(%rsp),%r13
jmp TARGET <SYM>
mov    0x20(%rsp),%rdx
movzbl 0x364(%rdx),%r12d
mov    0x360(%rdx),%r14d
xor    %r8d,%r8d
xor    %r15d,%r15d
mov    0x8(%rsp),%rbx
mov    0x28(%rsp),%rdx
mov    $0x28,%esi
jmp TARGET <SYM>
mov    $0x1,%al
mov    %r11,%rdx
lea    -0x2a25ea(%rip),%r11
mov    $0x11,%ecx
cmpq   $0xffffffffffffffff,0x300(%rdx)
je TARGET <SYM>
cmpq   $0xffffffffffffffff,(%rsi)
mov    0x18(%rsp),%r13
je TARGET <SYM>
mov    0x20(%rsp),%rdx
movzbl 0x454(%rdx),%r12d
mov    0x450(%rdx),%r14d
jmp TARGET <SYM>
mov    0x20(%rsp),%rdx
movzbl 0x364(%rdx),%r12d
mov    0x360(%rdx),%r14d
xor    %r15d,%r15d
xor    %r8d,%r8d
mov    0x8(%rsp),%rbx
jmp TARGET <SYM>
mov    $0x2,%r12b
mov    $0xffffffff,%r14d
xor    %r8d,%r8d
xor    %r15d,%r15d
mov    0x18(%rsp),%r13
jmp TARGET <SYM>
mov    0x20(%rsp),%rdx
movzbl 0x364(%rdx),%r12d
mov    0x360(%rdx),%r14d
jmp TARGET <SYM>
mov    $0x2,%r12b
mov    $0xffffffff,%r14d
xor    %r8d,%r8d
xor    %r15d,%r15d
mov    0x18(%rsp),%r13
jmp TARGET <SYM>
mov    $0x2,%r12b
mov    $0xffffffff,%r14d
xor    %r8d,%r8d
xor    %r15d,%r15d
mov    0x18(%rsp),%r13
jmp TARGET <SYM>
mov    0x20(%rsp),%rdx
movzbl 0x364(%rdx),%r12d
mov    0x360(%rdx),%r14d
xor    %r8d,%r8d
xor    %r15d,%r15d
mov    0x8(%rsp),%rbx
mov    0x28(%rsp),%rdx
mov    $0x27,%esi
jmp TARGET <SYM>
mov    $0x2,%r12b
mov    $0xffffffff,%r14d
xor    %r8d,%r8d
xor    %r15d,%r15d
mov    0x18(%rsp),%r13
jmp TARGET <SYM>
mov    0x20(%rsp),%rdx
movzbl 0x364(%rdx),%r12d
mov    0x360(%rdx),%r14d
xor    %r8d,%r8d
xor    %r15d,%r15d
mov    0x8(%rsp),%rbx
mov    0x28(%rsp),%rdx
mov    $0x19,%esi
jmp TARGET <SYM>
mov    0x20(%rsp),%rdx
movzbl 0x364(%rdx),%r12d
mov    0x360(%rdx),%r14d
xor    %r8d,%r8d
xor    %r15d,%r15d
mov    0x8(%rsp),%rbx
mov    0x28(%rsp),%rdx
mov    $0x24,%esi
jmp TARGET <SYM>
mov    0x20(%rsp),%rdx
movzbl 0x364(%rdx),%r12d
mov    0x360(%rdx),%r14d
xor    %r8d,%r8d
xor    %r15d,%r15d
mov    0x8(%rsp),%rbx
mov    0x28(%rsp),%rdx
mov    $0x1d,%esi
jmp TARGET <SYM>
mov    $0x2,%r12b
mov    $0xffffffff,%r14d
xor    %r8d,%r8d
xor    %r15d,%r15d
mov    0x18(%rsp),%r13
jmp TARGET <SYM>
mov    0x20(%rsp),%rdx
movzbl 0x364(%rdx),%r12d
mov    0x360(%rdx),%r14d
xor    %r8d,%r8d
xor    %r15d,%r15d
mov    0x8(%rsp),%rbx
mov    0x28(%rsp),%rdx
mov    $0x21,%esi
jmp TARGET <SYM>
mov    0x20(%rsp),%rdx
movzbl 0x364(%rdx),%r12d
mov    0x360(%rdx),%r14d
xor    %r8d,%r8d
xor    %r15d,%r15d
mov    0x8(%rsp),%rbx
mov    0x28(%rsp),%rdx
mov    $0x3a,%esi
jmp TARGET <SYM>
mov    0x20(%rsp),%rsi
cmpq   $0xffffffffffffffff,0x300(%rsi)
je TARGET <SYM>
lea    0x360(%rsi),%rax
lea    0x450(%rsi),%rcx
lea    0x454(%rsi),%rdx
cmpq   $0xffffffffffffffff,0x3f0(%rsi)
lea    0x364(%rsi),%rsi
cmove  %rax,%rcx
mov    (%rcx),%eax
cmovne %rdx,%rsi
movzbl (%rsi),%ecx
mov    $0x2,%dl
jmp TARGET <SYM>
lea    -0x2b7be7(%rip),%r11
mov    $0x8,%ecx
mov    $0x11,%r9d
cmp    $0xffffffffffffffff,%rdi
jne TARGET <SYM>
mov    $0x2,%r12b
mov    $0xffffffff,%r14d
xor    %r15d,%r15d
mov    0x8(%rsp),%rbx
jmp TARGET <SYM>
mov    $0x3,%dl
mov    0x18(%rsp),%rsi
mov    %dl,(%rsi)
mov    %cl,0x1(%rsi)
mov    %eax,0x4(%rsi)
movl   $0x6,0x8(%rsi)
movq   $0x0,0x10(%rsi)
jmp TARGET <SYM>
