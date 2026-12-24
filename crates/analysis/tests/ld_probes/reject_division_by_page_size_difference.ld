/* CONSTANT(MAXPAGESIZE) - CONSTANT(MAXPAGESIZE) is 0 for any page size
   that -z max-page-size sets: GNU ld 2.42 stops with "/ by zero". */
x = 1 / (CONSTANT(MAXPAGESIZE) - CONSTANT(MAXPAGESIZE));
SECTIONS { .text : { *(.text) } }
