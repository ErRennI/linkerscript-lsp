/* expect: unknown-constant */
/* GNU ld knows `MAXPAGESIZE` and `COMMONPAGESIZE` in `CONSTANT`, and stops
   with "unknown constant" where it evaluates any other name. */
SECTIONS { .text : { *(.text) } }
x = CONSTANT(PAGESIZE);
