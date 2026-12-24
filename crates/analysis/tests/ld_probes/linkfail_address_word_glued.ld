/* expect: glued-operator */
/* GNU ld 2.42 reads `base+0x10`, the first word of the address, as one
   symbol name: "non constant or forward reference address expression
   for section .text" unless an input file defines it. */
base = 0x100;
SECTIONS { .text base+0x10 : { *(.text) } }
