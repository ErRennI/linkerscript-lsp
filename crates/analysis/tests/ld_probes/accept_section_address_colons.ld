/* A space, a number or a `)` before the `:` of a section header. */
x = 0x1000;
SECTIONS { .text x : { *(.text) } .data 0x2000: { *(.data) } .bss (0x3000): { *(.bss) } }
