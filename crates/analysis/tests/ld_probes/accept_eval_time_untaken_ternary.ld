/* GNU ld 2.42 does not evaluate divisions inside untaken ternary branches
   at evaluation time. */
x = DEFINED(a) ? (1 / DEFINED(a)) : 1;
y = ABSOLUTE(0) ? (1 / ABSOLUTE(0)) : 1;
SECTIONS { .text : { *(.text) } }
