/* expect: constant-division */
/* GNU ld 2.42 accepts quoted constant names in `CONSTANT("MAXPAGESIZE")` and
   stops on division by zero when they cancel out. */
x = 1 / (CONSTANT("MAXPAGESIZE") - CONSTANT("MAXPAGESIZE"));
SECTIONS { .text : { *(.text) } }
