/* expect: unplaced-section */
/* GNU ld 2.42 places output sections in order, and knows the address of
   one only once it has placed it: "non constant or forward reference
   address expression for section .text", unless a script that ld reads
   before this one places .data. */
SECTIONS {
    .text ADDR(.data) + 0x1000 : { *(.text) }
    .data 0x100 : { *(.data) }
}
