/* For GNU ld `~` is only a prefix operator: `a ~ b` is a syntax error. */
a = 1;
b = 2;
x = a ~ b;
SECTIONS { .text : { *(.text) } }
