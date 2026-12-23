/* `bad` is a number for GNU ld in expressions, no name for `DEFINED`: a
   syntax error. */
SECTIONS { .text : { *(.text) } }
x = DEFINED(bad) ? 1 : 0;
