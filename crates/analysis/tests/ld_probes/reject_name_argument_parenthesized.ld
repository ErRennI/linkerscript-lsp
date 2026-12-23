/* GNU ld wants a name as the argument of `CONSTANT`, not an expression in
   parentheses: a syntax error. */
SECTIONS { .text : { *(.text) } }
x = CONSTANT((MAXPAGESIZE));
