/* GNU ld reads the first word of a section address on through `:`:
   `/a:` is the address, and no `:` follows, a syntax error. */
"/a" = 0x1000;
"/a:" = 0x1000;
SECTIONS { .text /a: { *(.text) } }
