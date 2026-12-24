/* A section of an OVERLAY takes no memory region: a syntax error. */
MEMORY { RAM : ORIGIN = 0, LENGTH = 1M }
SECTIONS { OVERLAY : { .o1 { *(.text) } >RAM .o2 { *(.data) } } >RAM }
