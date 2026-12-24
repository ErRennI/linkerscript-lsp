/* GNU ld wants a name as the argument of `DEFINED`: `a-b` is no name in
   an expression, a syntax error. */
SECTIONS { .text : { *(.text) } }
x = DEFINED(a-b) ? 1 : 0;
