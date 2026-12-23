/* `$AB` is a number for GNU ld in commands: no region name, a syntax
   error. */
MEMORY { $AB : ORIGIN = 0, LENGTH = 1M }
SECTIONS { .text : { *(.text) } }
