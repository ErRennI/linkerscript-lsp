/* expect: dot-in-dropped-section */
/* The inputs decide whether the constraint keeps this /DISCARD/, but GNU
   ld 2.42 stops at the assignment to `.` either way: with "illegal use of
   `/DISCARD/' section" where it keeps it, as here, or with "invalid
   assignment to location counter" where it drops it. */
SECTIONS { /DISCARD/ : ONLY_IF_RO { *(.text) . = 4; } }
