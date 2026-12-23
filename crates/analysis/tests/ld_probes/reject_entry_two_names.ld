/* `ENTRY` takes one name: GNU ld stops with a syntax error at the second. */
ENTRY(_start main)
SECTIONS { .text : { *(.text) } }
