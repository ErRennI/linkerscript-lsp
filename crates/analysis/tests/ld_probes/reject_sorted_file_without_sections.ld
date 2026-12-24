/* A sorted file pattern needs its list of sections: a syntax error. */
SECTIONS { .text : { SORT(*) *(.text) } }
