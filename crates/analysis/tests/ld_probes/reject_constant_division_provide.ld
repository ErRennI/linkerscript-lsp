/* expect: constant-division */
/* GNU ld works out a constant division as it reads the script, in a
   `PROVIDE` never used too: "% by zero". */
SECTIONS { .text : { *(.text) } }
PROVIDE(unused = 4 % 0);
