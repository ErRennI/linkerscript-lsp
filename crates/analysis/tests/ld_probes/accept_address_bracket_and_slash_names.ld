/* In the first word of an output section's address, which GNU ld 2.42
   reads as it reads names in commands, `[` and `]` go on with a name and
   `/` alone is a name: these are the symbols defined here, and `/*`
   right after such a word opens no comment. */
"x[1]" = 0x10000;
"x[" = 0x20000;
"/" = 0x30000;
"a[b]c" = 0x40000;
"x[1]/" = 0x2800;
SECTIONS {
    .text x[1] : { *(.text) }
    .a x[ : { LONG(0) }
    .b / : { LONG(1) }
    .c a[b]c + 0x100 (NOLOAD) : { LONG(2) }
    .d / / 2 + 0x20000 : { LONG(3) }
    .e x[1]/* 0x20 + 0x80000 : { LONG(4) }
}
