/* expect: assignment-as-file */
/* GNU ld 2.42 reads `x=.` in a section body as a file name, whatever
   follows it: "cannot find x=.". */
SECTIONS { .text : { x=. *(.text) } }
