/* An ONLY_IF_RO /DISCARD/ with no input section description is kept
   whatever the inputs: GNU ld 2.42 stops with "illegal use of
   `/DISCARD/' section" at the data in it. */
SECTIONS { .text : { *(.text) } /DISCARD/ : ONLY_IF_RO { LONG(0) } }
