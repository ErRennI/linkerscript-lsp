/* GNU ld reads the names of `EXTERN` as names in expressions, where
   `ABh` is a number: a syntax error. */
SECTIONS { .text : { *(.text) } }
EXTERN(ABh)
