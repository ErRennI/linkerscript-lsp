/* GNU ld 2.42 keeps a SPECIAL section whatever the inputs, and the
   assignment makes it make the section: it stops with "nonconstant
   expression for section alignment". */
SECTIONS {
    .text : { *(.text) }
    .x : ALIGN(SIZEOF(.text)) SPECIAL { x = .; }
}
