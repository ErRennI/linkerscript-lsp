/* expect: constant-division */
/* GNU ld 2.42 stops on division by zero in a PHDR segment-type expression
   (unlike `AT(...)` and `FLAGS(...)` qualifiers). */
PHDRS { p ABSOLUTE(1 / ABSOLUTE(0)); }
SECTIONS { .text : { *(.text) } :p }
