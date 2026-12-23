/* expect: glued-comma */
/* GNU ld 2.42 reads a comma alone between input section descriptions as
   a file name: "cannot find ,". */
SECTIONS { .text : { *(.text) , *(.data) } }
