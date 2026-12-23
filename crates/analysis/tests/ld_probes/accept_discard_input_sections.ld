/* Input section descriptions in /DISCARD/, with KEEP, CONSTRUCTORS, an
   address, AT(...) and a fill after it, which GNU ld 2.42 takes. */
SECTIONS {
    .text : { *(.text) }
    /DISCARD/ 0x100 : AT(0x100) { *(.comment) KEEP(*(.note.x)) CONSTRUCTORS } =0
}
