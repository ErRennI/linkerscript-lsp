/* expect: constant-division */
/* GNU ld 2.42 crashes with SIGFPE on `i64::MIN / -1` at evaluation time too. */
x = ABSOLUTE(-0x8000000000000000) / ABSOLUTE(-1);
SECTIONS { .text : { *(.text) } }
