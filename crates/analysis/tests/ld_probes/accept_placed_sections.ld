/* Uses of ADDR and LOADADDR that GNU ld 2.42 evaluates after it has
   placed the section, or that it may not evaluate before: in symbol
   assignments, data, ASSERT, the AT(...) of the section itself, the
   untaken branch of ?:, and the statements after the section. */
SECTIONS {
    . = 1 ? 0 : ADDR(.data);
    . = DEFINED(none) ? ADDR(.data) : 0;
    .text : AT(ADDR(.text)) { *(.text) LONG(ADDR(.data)) }
    start = ADDR(.data);
    ASSERT(ADDR(.data) >= 0, "m")
    .rodata ADDR(.text) + 0x100 : AT(LOADADDR(.text) + 0x100) { . += ADDR(.text); *(.rodata) }
    OVERLAY ADDR(.rodata) + 0x100 : AT(ADDR(.ov1)) { .ov1 { *(.ov1) } .ov2 { . = ADDR(.ov1); } }
    .data 0x400 : { *(.data) }
    . = ADDR(.data);
}
SECTIONS { . = LOADADDR(.data); .bss : { *(.bss) } }
