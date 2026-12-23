/* expect: undefined-region */
/* GNU ld 2.42 stops at a REGION_ALIAS of a region no script declares:
   "memory region `ROM' for alias `A' does not exist". A script given
   before with -T that declares ROM makes it link, so it is a Warning. */
REGION_ALIAS("A", ROM);
SECTIONS { .text : { *(.text) } > A }
