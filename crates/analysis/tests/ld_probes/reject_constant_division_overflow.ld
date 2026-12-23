/* expect: constant-division */
/* GNU ld works out a constant division as it reads the script, and
   crashes on the quotient of the smallest 64-bit value by -1. */
SECTIONS { .text : { *(.text) } }
x = 1 ? 1 : -0x8000000000000000 / -1;
