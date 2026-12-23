/* GNU ld 2.42 wants a section name pattern in the parentheses of an
   input section description: `*()` is a syntax error. */
SECTIONS { .text : { *(.text) *() } }
