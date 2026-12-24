/* expect: glued-operator */
/* The address of .text is the symbol `x:` for GNU ld 2.42, which no
   script or input defines here: "non constant or forward reference
   address expression for section .text". */
x = 0x1000;
SECTIONS { .text x: : { *(.text) } }
