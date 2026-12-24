/* GNU ld reads `A,` as one name, and then `RAM` with no comma before it:
   a syntax error. */
MEMORY { RAM : ORIGIN = 0, LENGTH = 1M }
REGION_ALIAS(A, RAM)
SECTIONS { .text : { *(.text) } > A }
