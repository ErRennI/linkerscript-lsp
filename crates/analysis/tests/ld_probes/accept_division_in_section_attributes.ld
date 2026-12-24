/* GNU ld 2.42 works out the address of an output section where its
   constraint keeps the section, its AT and ALIGN where it makes the
   section, and its SUBALIGN where it places an input section in it by a
   description of its body. It does none of that here, and links: an
   ONLY_IF_RO section that a writable .data drops; sections that get no
   input section and have no statement that makes them; SUBALIGN with no
   input section description; an ONLY_IF_RW section with no input section
   description, which it drops whatever the inputs; /DISCARD/, which it
   never makes. An input section placed in any but the last four would
   make ld stop with "/ by zero" or "unknown constant", as would one of the
   name of the section that no description takes (an orphan). */
SECTIONS {
    .text : { *(.text) }
    .x1 1 / ABSOLUTE(0) : ONLY_IF_RO { *(.data) }
    .x2 : AT(1 / ABSOLUTE(0)) ONLY_IF_RO { *(.data) x = .; }
    .x3 : ALIGN(1 / ABSOLUTE(0)) { }
    .x4 : AT(1 / ABSOLUTE(0)) { CONSTRUCTORS }
    .x5 : AT(LOADADDR(.text) / ABSOLUTE(0)) { *(.none) }
    .x6 : SUBALIGN(1 % ABSOLUTE(0)) { *(.none) }
    .x7 : AT(1 / (CONSTANT(MAXPAGESIZE) - CONSTANT(MAXPAGESIZE))) { *(.none) }
    .x8 : AT(1 / ABSOLUTE(0)) { *(.text) }
    .x9 : ALIGN(CONSTANT(PAGESIZE)) { *(.none) }
    .y1 : SUBALIGN(1 / ABSOLUTE(0)) { LONG(0) }
    .y2 1 / ABSOLUTE(0) : AT(CONSTANT(PAGESIZE)) ONLY_IF_RW { LONG(0) }
    OVERLAY : SUBALIGN(1 / ABSOLUTE(0)) { .o1 { LONG(0) } }
    /DISCARD/ : AT(1 / ABSOLUTE(0)) ALIGN(CONSTANT(PAGESIZE)) { *(.none) }
}
