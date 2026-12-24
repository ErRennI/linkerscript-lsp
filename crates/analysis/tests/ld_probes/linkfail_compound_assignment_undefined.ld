/* expect: undefined-symbol */
/* x += 1 reads x: GNU ld 2.42 stops with "undefined symbol `x' referenced
   in expression" where nothing else defines it. */
SECTIONS { .text : { *(.text) } }
x += 1;
