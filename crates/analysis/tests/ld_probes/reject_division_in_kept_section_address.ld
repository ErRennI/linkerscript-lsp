/* An ONLY_IF_RO section with nothing in its body that places input
   sections is kept whatever the inputs: GNU ld 2.42 works out its address
   and stops with "/ by zero". */
SECTIONS {
    .text : { *(.text) }
    .x 1 / ABSOLUTE(0) : ONLY_IF_RO { LONG(0) }
}
