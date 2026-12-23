/* expect: segment-type */
/* GNU ld knows no segment type `PT_load`: "unknown phdr type". */
PHDRS { p PT_load; }
SECTIONS { .text : { *(.text) } :p }
