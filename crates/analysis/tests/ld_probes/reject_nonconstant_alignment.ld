/* GNU ld 2.42 works out the ALIGN(...) of an output section as it makes
   the section, before it places any: "nonconstant expression for section
   alignment", although .a comes first. */
SECTIONS {
    .a 0x100 : { *(.text) }
    .b : ALIGN(SIZEOF(.a)) { *(.data) }
}
