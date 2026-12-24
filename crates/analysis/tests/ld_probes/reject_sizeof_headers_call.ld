/* `SIZEOF_HEADERS` is no function for GNU ld but a value of its own: a
   `(` after it is a syntax error. */
SECTIONS { . = SIZEOF_HEADERS(); .text : { *(.text) } }
