/* expect: included-twice */
INCLUDE included/twice_alias.ld
INCLUDE included/twice_alias.ld
SECTIONS { .text : { *(.text) } > R }
