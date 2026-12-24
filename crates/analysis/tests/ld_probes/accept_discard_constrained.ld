/* A constraint keeps a /DISCARD/ section or not by its input sections:
   with no input section, GNU ld 2.42 drops this ONLY_IF_RW one, and the
   assignment in it is no "illegal use"; a writable input section placed
   there would make ld stop. */
SECTIONS { .text : { *(.text) } /DISCARD/ : ONLY_IF_RW { x = .; *(.none) } }
