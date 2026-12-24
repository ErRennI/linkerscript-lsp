/* GNU ld reads the `{` after the name of an overlay section in its WILD
   state, where `*` starts a name: a syntax error, unlike `|`. */
SECTIONS { OVERLAY 0x2000 : AT(0x8000) { .o1 * { *(.a) } } }
