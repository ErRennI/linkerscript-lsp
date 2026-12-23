/* `y[0]` is the symbol `y` and the number 0 for GNU ld, which skips `[`
   and `]` in expressions: a number cannot follow a symbol there. */
y = 1;
x = y[0];
SECTIONS { .text : { *(.text) } }
