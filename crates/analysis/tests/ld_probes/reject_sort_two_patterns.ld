/* A sort takes one pattern: `.a,` and `.b` are two, a syntax error. */
SECTIONS { .text : { SORT(.a, .b) *(.text) } }
