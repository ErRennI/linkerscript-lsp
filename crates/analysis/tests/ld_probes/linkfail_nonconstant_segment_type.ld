/* expect: segment-type */
/* A symbol in the expression of a segment type, defined or not, makes it
   "nonconstant expression for program header type" for GNU ld. */
T = 4;
PHDRS { p T + 0; }
SECTIONS { .text : { *(.text) } :p }
