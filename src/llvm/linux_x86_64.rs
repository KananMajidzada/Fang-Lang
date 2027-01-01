use std::fmt::Write as _;

// Each helper has its own section so hosted links can discard unused code.
pub(super) fn memory_helpers(assembly: &mut String, mut include: impl FnMut(&str) -> bool) {
    for (name, body) in [
        (
            "memcpy",
            "movq %rdi, %rax\nmovq %rdx, %rcx\nrep movsb\nretq\n",
        ),
        (
            "memset",
            "movq %rdi, %r8\nmovq %rdx, %rcx\nmovl %esi, %eax\nrep stosb\nmovq %r8, %rax\nretq\n",
        ),
        (
            "memmove",
            "movq %rdi, %rax
movq %rdx, %rcx
testq %rcx, %rcx
jz .Lfang_memmove_done
cmpq %rsi, %rdi
jbe .Lfang_memmove_forward
leaq -1(%rdi,%rcx), %rdi
leaq -1(%rsi,%rcx), %rsi
std
rep movsb
cld
retq
.Lfang_memmove_forward:
rep movsb
.Lfang_memmove_done:
retq
",
        ),
    ] {
        if include(name) {
            let _ = write!(
                assembly,
                "\
.section .text.fang.{name},\"ax\",@progbits
.weak {name}
.type {name},@function
{name}:
{body}.size {name}, .-{name}
"
            );
        }
    }
}

pub(super) fn test_startup(assembly: &mut String, count: usize) {
    // The driver passes the discovery index and the test's generated input.
    let _ = write!(
        assembly,
        "cmpq $3, (%rsp)
jne .Lbad_test_argument
movq 24(%rsp), %r8
movq 16(%rsp), %rsi
call .Ltest_parse_u64
jc .Lbad_test_argument
movabsq ${count}, %rdx
cmpq %rdx, %rax
jae .Lbad_test_argument
movq %rax, %r9
movq %r8, %rsi
call .Ltest_parse_u64
jc .Lbad_test_argument
movq %r9, %rdi
movq %rax, %rsi
andq $-16, %rsp
call .fang.dispatch.tests
movl %eax, %edi
jmp .Ltest_exit
.Lbad_test_argument:
movl $2, %edi
jmp .Ltest_exit
.Ltest_parse_u64:
xorl %eax, %eax
movl $10, %ecx
.Ltest_digit:
movzbl (%rsi), %edi
subl $48, %edi
cmpl $9, %edi
ja .Ltest_invalid_integer
mulq %rcx
jc .Ltest_invalid_integer
addq %rdi, %rax
jc .Ltest_invalid_integer
incq %rsi
cmpb $0, (%rsi)
jne .Ltest_digit
clc
retq
.Ltest_invalid_integer:
stc
retq
.Ltest_exit:
"
    );
}
