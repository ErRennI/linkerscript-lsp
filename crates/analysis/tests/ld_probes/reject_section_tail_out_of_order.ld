/* `>region` after `AT>region` is a syntax error for GNU ld: it takes the
   parts of the tail in order. */
MEMORY { RAM : ORIGIN = 0, LENGTH = 1M  ROM : ORIGIN = 1M, LENGTH = 1M }
SECTIONS { .text : { *(.text) } AT>ROM >RAM }
