/* expect: duplicate-region */
/* GNU ld 2.42 rejects `REGION_ALIAS("A", A)` unconditionally whether `A` is
   defined before it or not. */
REGION_ALIAS("A", A)
SECTIONS { .text : { *(.text) } }
