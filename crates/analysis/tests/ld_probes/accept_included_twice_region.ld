/* expect: included-twice */
INCLUDE included/twice_region.ld
INCLUDE included/twice_region.ld
SECTIONS { .text : { *(.text) } > R }
