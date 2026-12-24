/* Addresses that GNU ld 2.42 reads as written: in parentheses, with
   spaces, an operator that no name has (`*`), a number first, and the
   first word as the symbol it is for ld. */
base = 0x100;
"base+0x10" = 0x1000;
SECTIONS {
    .text (base+0x10) : { *(.text) }
    .a base + 0x200 : { *(.a) }
    .b base*4 : { *(.b) }
    .c 0x600-2 : { LONG(0) }
    .d base+0x10 + 0x700 : { LONG(0) }
    OVERLAY base+0x2000 : { .e { LONG(0) } }
}
