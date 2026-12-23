/* GNU ld reads ASSERT in its EXPRESSION state, where `|` is an operator:
   a syntax error, unlike `|` before other commands. */
ASSERT | (1, m)
SECTIONS { .text : { *(.text) } }
