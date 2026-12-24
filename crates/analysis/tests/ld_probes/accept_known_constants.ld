/* The constants GNU ld knows, quoted or not, and an unknown one in a
   branch never taken and in a PROVIDE never used, which it never
   evaluates. */
SECTIONS { .text : { *(.text) } }
x = CONSTANT(MAXPAGESIZE) + CONSTANT("COMMONPAGESIZE");
y = 1 ? 1 : CONSTANT(PAGESIZE);
PROVIDE(z = CONSTANT(PAGESIZE));
