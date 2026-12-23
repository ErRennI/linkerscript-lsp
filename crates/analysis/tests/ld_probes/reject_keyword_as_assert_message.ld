/* The message of `ASSERT` is a name of the EXPRESSION state of GNU ld,
   where `NEXT` is a keyword: a syntax error. */
SECTIONS { .text : { *(.text) } }
ASSERT(1, NEXT);
