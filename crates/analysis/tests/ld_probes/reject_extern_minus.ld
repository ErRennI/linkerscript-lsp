/* GNU ld reads the names of `EXTERN` in its EXPRESSION state, where `-`
   is an operator: a syntax error. */
EXTERN(a-b)
SECTIONS { .text : { *(.text) } }
