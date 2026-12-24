/* A comma alone in the parentheses of an input section description is a
   section name pattern for GNU ld 2.42, which matches no section here. */
SECTIONS { .text : { *(.text) *(,) *( , .text.x) } }
