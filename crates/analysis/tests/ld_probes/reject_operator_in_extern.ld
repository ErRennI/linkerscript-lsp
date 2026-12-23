/* GNU ld reads the arguments of EXTERN as expressions, where `|` is an
   operator: a syntax error, unlike `|` in other commands. */
EXTERN(a | b)
SECTIONS { .text : { *(.text) } }
