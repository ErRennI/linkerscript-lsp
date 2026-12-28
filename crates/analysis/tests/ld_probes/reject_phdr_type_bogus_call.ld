/* expect: unknown-function */
/* GNU ld 2.42 rejects an unknown function call used as a PHDR segment type. */
PHDRS { p BOGUS(1); }
SECTIONS { .text : { *(.text) } :p }
