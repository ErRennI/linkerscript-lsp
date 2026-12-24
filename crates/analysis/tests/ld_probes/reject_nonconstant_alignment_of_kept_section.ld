/* An ONLY_IF_RO section with nothing in its body that places input
   sections is kept whatever the inputs, and its data makes GNU ld 2.42
   make it: it works out the alignment and stops with "nonconstant
   expression for section alignment". */
SECTIONS {
    .text : { *(.text) }
    .x : ALIGN(SIZEOF(.text)) ONLY_IF_RO { LONG(0) }
}
