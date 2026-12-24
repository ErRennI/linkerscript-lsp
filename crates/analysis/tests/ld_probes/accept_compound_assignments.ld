/* Compound assignments of symbols that a plain assignment or PROVIDE
   defines, before or after them, and of the location counter. */
SECTIONS { .text : { *(.text) . += 4; } }
x += 1;
x = 2;
PROVIDE(y = 1);
y |= 2;
