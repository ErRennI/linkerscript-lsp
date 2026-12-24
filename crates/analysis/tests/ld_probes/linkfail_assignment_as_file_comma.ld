/* expect: assignment-as-file */
/* GNU ld 2.42 reads `x=1,` in a section body as a file name, the comma
   included: "cannot find x=1,". */
SECTIONS { .text : { *(.text) x=1, y = 2; } }
