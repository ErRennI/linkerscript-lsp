/* GNU ld 2.42 checks the condition of an ASSERT in its last pass over
   the script, which runs assignments, data and ASSERT statements. It
   works out the attributes of an output section or an overlay, fills and
   memory regions before that, and links here whatever the inputs: none
   of these ASSERTs stops it. (Each is 0, which places nothing on
   another section here.) */
MEMORY { R : ORIGIN = 0x10000 + ASSERT(0, "origin"), LENGTH = 1M + ASSERT(0, "length") }
SECTIONS {
    .text : { *(.text) } > R
    .x1 0x30000 + ASSERT(0, "address") : { x = .; } > R
    .x2 : AT(0x40000 + ASSERT(0, "load address")) { LONG(0) } > R
    .x3 : ALIGN(4 + ASSERT(0, "alignment")) { *(.data) LONG(0) } > R
    .x4 : SUBALIGN(4 + ASSERT(0, "subalignment")) { *(.data) } > R
    .x5 : { LONG(0) FILL(ASSERT(0, "fill")) } > R =ASSERT(0, "fill expression")
    OVERLAY 0x50000 + ASSERT(0, "overlay") : AT(0x60000 + ASSERT(0, "overlay load")) {
        .o1 { LONG(0) } =ASSERT(0, "member fill")
    } > R
}
