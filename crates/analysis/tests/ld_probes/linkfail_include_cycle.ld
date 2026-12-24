/* expect: include-cycle */
/* GNU ld stops at an INCLUDE of a file it is reading: "linker script file
   'linkfail_include_cycle.ld' appears multiple times". */
INCLUDE linkfail_include_cycle.ld
SECTIONS { .text : { *(.text) } }
