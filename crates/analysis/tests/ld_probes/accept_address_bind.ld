/* GNU ld 2.42 still reads an output section's address in the syntax of
   SunOS's linker: BIND(addr), with BLOCK(align) after it, whose
   expression ld does not use, and a section type. */
x = 0x6000;
SECTIONS {
    .text BIND(0x4000) : { *(.text) }
    .a BIND (x) BLOCK(16) : { LONG(0) }
    .b BIND(0x8000) (NOLOAD) : { LONG(1) }
    .c BIND(0x9000)BLOCK(CONSTANT(FOO)) (NOLOAD) : { LONG(2) }
}
