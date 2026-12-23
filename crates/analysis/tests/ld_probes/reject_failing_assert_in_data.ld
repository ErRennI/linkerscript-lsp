/* GNU ld 2.42 runs the data of a section body in its last pass over the
   script, where it checks an ASSERT: it stops with the message, also in
   an ONLY_IF_RW section that it drops for want of input sections. */
SECTIONS {
    .text : { *(.text) }
    .x : ONLY_IF_RW { LONG(ASSERT(0, "data")) }
}
