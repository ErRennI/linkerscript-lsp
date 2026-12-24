/* expect: region-alias-order */
/* `> A` before `REGION_ALIAS("A", RAM)`: GNU ld makes up a region `A` at the
   use, and then stops at the alias, "redefinition of memory region alias". */
MEMORY { RAM : ORIGIN = 0, LENGTH = 1M }
SECTIONS { .text : { *(.text) } > A }
REGION_ALIAS("A", RAM);
