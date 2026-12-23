/* GNU ld 2.42 reads the names of EXTERN in its EXPRESSION state, which
   skips `[` with a warning ("ignoring invalid character"): then `1` is a
   number, where a name must be, a syntax error. */
EXTERN(a[1])
SECTIONS { .text : { *(.text) } }
