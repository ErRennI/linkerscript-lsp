/* expect: region-alias-order */
/* A `REGION_ALIAS` of a region declared only after it: "memory region
   `RAM' for alias `A' does not exist". */
REGION_ALIAS("A", RAM);
MEMORY { RAM : ORIGIN = 0, LENGTH = 1M }
SECTIONS { .text : { *(.text) } > A }
