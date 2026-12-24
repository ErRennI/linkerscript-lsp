/* GNU ld 2.42 keeps a SPECIAL /DISCARD/ whatever the inputs, and stops
   with "illegal use of `/DISCARD/' section" at the assignment in it. */
SECTIONS { .text : { *(.text) } /DISCARD/ : SPECIAL { x = .; } }
