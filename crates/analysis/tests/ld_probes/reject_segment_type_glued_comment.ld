/* GNU ld reads a segment type as an expression, where the `/` of a
   comment written right after a name goes on with the name: `PT_LOAD/`
   and then `* c * /`, a syntax error. */
PHDRS { p PT_LOAD/* c */; }
SECTIONS { .text : { *(.text) } :p }
