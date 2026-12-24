/* GNU ld 2.42 wants a version node at least in VERSION: a syntax error
   at the closing brace. */
SECTIONS { .text : { *(.text) } }
VERSION {
}
