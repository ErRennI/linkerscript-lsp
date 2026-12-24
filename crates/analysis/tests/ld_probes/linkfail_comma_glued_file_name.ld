/* expect: glued-comma */
/* GNU ld 2.42 reads `t.o,` as the file name, comma included: "cannot
   find t.o,". */
SECTIONS { .text : { *(.text) t.o,(.data) } }
