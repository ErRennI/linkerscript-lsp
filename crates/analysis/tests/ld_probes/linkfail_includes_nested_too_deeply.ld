/* expect: include-depth */
/* GNU ld reads 10 files of an INCLUDE chain at most, this one included:
   "includes nested too deeply" at the INCLUDE of the 11th. */
SEARCH_DIR(included)
INCLUDE chain1.ld
SECTIONS { .text : { *(.text) } }
