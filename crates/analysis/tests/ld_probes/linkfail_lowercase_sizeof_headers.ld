/* expect: undefined-symbol */
/* GNU ld 2.42 knows SIZEOF_HEADERS in capitals only: "undefined symbol
   `sizeof_headers' referenced in expression". */
SECTIONS { .text : { *(.text) } }
x = sizeof_headers;
