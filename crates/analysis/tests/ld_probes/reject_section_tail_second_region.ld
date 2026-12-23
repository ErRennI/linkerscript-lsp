/* A second `>` before `AT>` is a syntax error for GNU ld. */
MEMORY { RAM : ORIGIN = 0, LENGTH = 1M }
SECTIONS { .text : { *(.text) } >RAM > AT>RAM }
