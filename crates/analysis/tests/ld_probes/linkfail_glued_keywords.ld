/* expect: glued-operator */
/* GNU ld reads `SIZEOF_HEADERS/2` and `ALIGN/2` as symbols, not as the
   keywords they start with: "undefined symbol `SIZEOF_HEADERS/2'
   referenced in expression". */
SECTIONS { .text : { *(.text) } }
x = SIZEOF_HEADERS/2;
y = ALIGN/2;
