/* expect: nonconstant-fill */
/* GNU ld works out a fill as it reads the script: a symbol in it, even one
   defined before, is "nonconstant expression for fill value". */
fill = 0x90;
SECTIONS { .text : { *(.text) } =fill }
