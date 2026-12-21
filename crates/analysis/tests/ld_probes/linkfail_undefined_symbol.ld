/* expect: undefined-symbol */
x = missing_symbol;
SECTIONS { .text : { *(.text) } }
