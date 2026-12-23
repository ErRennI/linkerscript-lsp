/* GNU ld 2.42 works out the alignment of an output section where it
   makes the section. It makes none of these here: an empty body, input
   section descriptions that match no input section, CONSTRUCTORS, and an
   ONLY_IF_RW section with no input section description, which it drops
   whatever the inputs. An input section placed in one of the first three
   would make ld stop, as would one of the name of the section that no
   description takes (an orphan). */
SECTIONS {
    .text : { *(.text) }
    .x1 : ALIGN(SIZEOF(.text)) { }
    .x2 : ALIGN(ALIGN(4)) { KEEP(*(.none)) }
    .x3 : ALIGN(NEXT(4)) { CONSTRUCTORS }
    .x4 : ALIGN(SIZEOF(.text)) ONLY_IF_RW { x = .; }
}
