/* A version node with nothing in it, which GNU ld 2.42 takes. */
SECTIONS { .text : { *(.text) } }
VERSION { V1 { }; }
