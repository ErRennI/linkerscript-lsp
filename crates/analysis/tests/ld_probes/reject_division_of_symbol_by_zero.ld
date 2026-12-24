/* A symbol divided by 0: GNU ld 2.42 works it out only as it evaluates
   it, and stops there with "/ by zero" whatever the symbol is. */
x = y / 0;
y = 1;
SECTIONS { .text : { *(.text) } }
