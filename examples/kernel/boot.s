.section .multiboot,"a"
.balign 4
multiboot_header:
    .long 0x1badb002
    .long 0x10000
    .long -(0x1badb002 + 0x10000)
    .long multiboot_header, load_start, load_end, bss_end, _boot

.section .text.boot,"ax"
.code32
.globl _boot
_boot:
    cli
    cld
    movl $stack_top, %esp
    lgdt gdt_pointer

    # Enable PAE and x86-64 SSE state handling before entering long mode.
    movl %cr4, %eax
    orl $0x620, %eax
    movl %eax, %cr4
    movl $pml4, %eax
    movl %eax, %cr3
    movl $0xc0000080, %ecx
    rdmsr
    orl $0x100, %eax
    wrmsr
    movl %cr0, %eax
    andl $0xfffffff3, %eax
    orl $0x80000002, %eax
    movl %eax, %cr0
    ljmp $8, $long_mode

.code64
long_mode:
    movw $16, %ax
    movw %ax, %ds
    movw %ax, %es
    movw %ax, %ss
    leaq stack_top(%rip), %rsp
    call kernel_main
.globl kernel_halt
kernel_halt:
    cli
1:
    hlt
    jmp 1b

.globl port_read
port_read:
    movl %edi, %edx
    xorl %eax, %eax
    inb %dx, %al
    retq

.globl port_write
port_write:
    movl %edi, %edx
    movl %esi, %eax
    outb %al, %dx
    retq

.section .rodata.boot,"a"
.balign 8
gdt:
    .quad 0
    .quad 0x00af9a000000ffff
    .quad 0x00cf92000000ffff
gdt_pointer:
    .word gdt_pointer - gdt - 1
    .long gdt

.section .data.boot,"aw"
.balign 4096
pml4:
    .quad pdpt + 3
    .zero 4088
pdpt:
    .quad page_directory + 3
    .zero 4088
page_directory:
    .quad 0x83
    .zero 4088

.section .bss.stack,"aw",@nobits
.balign 16
    .skip 16384
stack_top:

.section .note.GNU-stack,"",@progbits
