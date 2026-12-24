/* GNU ld 2.42 stops with the message of an ASSERT whose condition is 0,
   whatever the input files hold. */
SECTIONS {
    .text : { *(.text) }
    ASSERT(0x10 - 2 * 8, "the layout needs a fix")
}
