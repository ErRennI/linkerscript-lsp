/* SIZEOF_HEADERS in capitals, and a symbol of another case that a
   script defines. */
Sizeof_Headers = 1;
SECTIONS { .text : { *(.text) } }
x = SIZEOF_HEADERS + Sizeof_Headers;
