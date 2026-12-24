/* GNU ld wants a section name as the argument of `ADDR`: `1` is none, a
   syntax error. */
SECTIONS { .text : { *(.text) } }
x = ADDR(1);
