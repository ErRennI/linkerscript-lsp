/* expect: nonconstant-fill */
/* The address of a section in FILL: "nonconstant expression for fill
   value". */
SECTIONS { .text : { *(.text) FILL(ADDR(.text)) } }
