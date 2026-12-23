/* The message of ASSERT is one name: with spaces around `/`, ld stops
   with a syntax error. */
a = 1;
ASSERT(1, a / 2);
SECTIONS { .text : { *(.text) } }
