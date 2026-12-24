/* Alignments that GNU ld 2.42 works out where it makes the section:
   symbols defined before or after, the location counter, constants. */
x = 0x10;
SECTIONS {
    .a 0x100 : ALIGN(x) { *(.text) }
    .b : ALIGN(y) { *(.data) }
    .c : ALIGN(.) { LONG(0) }
    .d : ALIGN(MAX(CONSTANT(COMMONPAGESIZE), 8)) { LONG(0) }
    .e : ALIGN(DEFINED(z) ? SIZEOF(.a) : 4) { LONG(0) }
    .f : ALIGN(ALIGN(8, 4)) SUBALIGN(ADDR(.a)) { LONG(0) }
}
y = 0x20;
