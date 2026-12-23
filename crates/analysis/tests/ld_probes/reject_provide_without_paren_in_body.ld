/* In a section body GNU ld reads `PROVIDE` as a keyword wherever its
   name ends with it: with no `(` after it, a syntax error. */
SECTIONS { .text : { PROVIDE *(.text) } }
