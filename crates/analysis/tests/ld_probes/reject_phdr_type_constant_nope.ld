/* expect: unknown-constant */
/* GNU ld 2.42 evaluates `CONSTANT(...)` as a segment type expression and
   stops on an unknown constant name. */
PHDRS { p CONSTANT(NOPE); }
SECTIONS { .text : { *(.text) } :p }
