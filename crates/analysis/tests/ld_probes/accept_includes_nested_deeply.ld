/* A chain of 10 files, this one included, which GNU ld reads. */
SEARCH_DIR(included)
INCLUDE chain2.ld
SECTIONS { .text : { *(.text) } }
