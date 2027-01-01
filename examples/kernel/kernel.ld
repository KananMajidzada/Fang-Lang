ENTRY(_boot)

SECTIONS {
    . = 0x100000;
    load_start = .;
    .multiboot : { KEEP(*(.multiboot)) }
    .text : { *(.text.boot) *(.text .text.*) }
    .rodata : { *(.rodata .rodata.*) }
    .data : { *(.data .data.*) }
    load_end = .;
    .bss (NOLOAD) : { *(.bss .bss.*) *(COMMON) }
    bss_end = .;
    /DISCARD/ : { *(.eh_frame .eh_frame.*) *(.note .note.*) }
}

ASSERT(bss_end <= 0x200000, "Fang kernel exceeds its initial identity map")
