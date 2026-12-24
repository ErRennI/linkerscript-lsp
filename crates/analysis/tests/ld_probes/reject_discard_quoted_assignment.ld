/* GNU ld 2.42 takes the quoted name for /DISCARD/ too, and stops with
   "illegal use of `/DISCARD/' section" at an assignment in it. */
SECTIONS { .text : { *(.text) } "/DISCARD/" : { x = .; } }
