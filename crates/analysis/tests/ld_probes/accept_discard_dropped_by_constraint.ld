/* An ONLY_IF_RW section with no input section description is dropped
   whatever the inputs: GNU ld 2.42 makes no section of these, and the
   data and the assignment in them are no "illegal use". */
SECTIONS {
    .text : { *(.text) }
    /DISCARD/ : ONLY_IF_RW { LONG(0) }
    /DISCARD/ : ONLY_IF_RW { x = .; }
}
