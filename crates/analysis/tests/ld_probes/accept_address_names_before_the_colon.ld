/* GNU ld 2.42 reads the first word of an address as in commands, on
   through a `:`: with the `:` of the section after it, the address is
   the symbol "x-1:" (map: .text at 0x2000). */
x = 0x1000;
"x-1:" = 0x2000;
SECTIONS { .text x-1: (NOLOAD) : { *(.text) } }
