/* `NOLOAD` is a keyword of the EXPRESSION state of GNU ld, no symbol: a
   syntax error. */
SECTIONS { .text : { *(.text) } }
x = NOLOAD;
