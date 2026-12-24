/* GNU ld 2.42 works out the AT and FLAGS of a segment without stopping
   at an ASSERT whose condition is 0: it links. */
PHDRS { p PT_LOAD AT(ASSERT(0, "no")) FLAGS(ASSERT(0, "no")); }
SECTIONS { .text : { *(.text) } :p }
