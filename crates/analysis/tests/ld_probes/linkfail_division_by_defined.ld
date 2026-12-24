/* expect: constant-division */
/* DEFINED(y) is 0 where GNU ld 2.42 evaluates it unless something
   defines y before: an input file named before the script, or a
   --defsym given before it. With neither, ld stops with "/ by zero". */
x = 1 / DEFINED(y);
SECTIONS { .text : { *(.text) } }
