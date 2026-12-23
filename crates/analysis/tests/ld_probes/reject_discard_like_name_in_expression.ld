/* GNU ld reads `y /DISCARDED/ 2` as `y`, `/`, the name `DISCARDED/` and
   `2`, which cannot follow it: a syntax error. */
y = 8;
x = y /DISCARDED/ 2;
SECTIONS { .text : { *(.text) } }
