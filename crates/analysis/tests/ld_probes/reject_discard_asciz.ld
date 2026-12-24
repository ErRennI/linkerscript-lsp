/* ASCIZ is data, which GNU ld 2.42 does not take in /DISCARD/: "illegal
   use of `/DISCARD/' section". */
SECTIONS { .text : { *(.text) } /DISCARD/ : { ASCIZ "x" } }
