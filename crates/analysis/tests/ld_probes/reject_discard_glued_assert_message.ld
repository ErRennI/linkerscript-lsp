/* `/DISCARD/` glued to more of a name is no message for GNU ld: a syntax
   error. */
SECTIONS { .text : { *(.text) } }
ASSERT(1, /DISCARD/x);
