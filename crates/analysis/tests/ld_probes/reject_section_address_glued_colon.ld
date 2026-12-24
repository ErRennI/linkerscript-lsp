/* GNU ld reads the first word of a section address on through `:`:
   `x:` is the address, and no `:` follows, a syntax error. */
x = 0x1000;
SECTIONS { .text x: { *(.text) } }
