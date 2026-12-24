/* An `=` starts no name for GNU ld: a syntax error. */
ENTRY(_start =)
SECTIONS { .text : { *(.text) } }
