/* GNU ld 2.42 reads AS_NEEDED alone in a file list as its keyword, which
   wants a `(`: a syntax error. */
GROUP(AS_NEEDED)
SECTIONS { .text : { *(.text) } }
