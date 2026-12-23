/* expect: constant-division */
/* GNU ld works out a constant division as it reads the script, in a
   branch of `?:` never taken too: "/ by zero". */
SECTIONS { .text : { *(.text) } }
x = 1 ? 1 : 2 / (1 - 1);
