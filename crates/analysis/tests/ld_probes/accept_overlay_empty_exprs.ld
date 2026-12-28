/* GNU ld 2.42 does not evaluate the address or `AT(...)` of an empty
   `OVERLAY` with no `OVERLAY_SECTION` children. */
SECTIONS {
    .text : { *(.text) }
    OVERLAY 1 / ABSOLUTE(0) : AT(CONSTANT(NOPE)) { }
}
