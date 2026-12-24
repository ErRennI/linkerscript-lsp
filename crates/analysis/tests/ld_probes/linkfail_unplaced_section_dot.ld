/* expect: unplaced-section */
/* An assignment to the location counter in a section reads its own
   address before GNU ld 2.42 has placed it: "invalid assignment to
   location counter". */
SECTIONS {
    .text : { *(.text) . = ADDR(.text) + 0x10; }
    .data : { *(.data) }
}
