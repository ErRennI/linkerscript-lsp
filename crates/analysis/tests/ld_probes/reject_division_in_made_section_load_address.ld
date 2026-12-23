/* GNU ld 2.42 makes a SPECIAL section with an assignment in its body
   whatever the inputs, works out its AT and stops with "/ by zero". */
SECTIONS {
    .text : { *(.text) }
    .x : AT(1 / ABSOLUTE(0)) SPECIAL { x = .; }
}
