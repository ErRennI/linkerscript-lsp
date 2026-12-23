/* `KEEP` is a keyword of the WILD state of GNU ld, where it reads section
   bodies: a syntax error. */
SECTIONS { .text : { *(.text) KEEP = 1; } }
