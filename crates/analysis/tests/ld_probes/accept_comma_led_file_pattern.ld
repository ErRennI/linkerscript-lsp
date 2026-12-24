/* expect: glued-comma */
/* GNU ld 2.42 reads `,*` as one file name pattern, which matches no file:
   no .data is placed in .text (its map). */
SECTIONS { .text : { *(.text) ,*(.data) } }
