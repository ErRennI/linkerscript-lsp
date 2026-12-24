/* A `(` after a function starts its arguments for GNU ld 2.42, also
   where a section type could start: these are the origin, length and
   size of a region and a section named NOLOAD, not functions with a
   section type. */
MEMORY { NOLOAD : ORIGIN = 0x10000, LENGTH = 0x100000 }
SECTIONS {
    NOLOAD : { *(.data) } > NOLOAD
    .text ORIGIN (NOLOAD) + 0x1000 : { *(.text) } > NOLOAD
    .a LENGTH (NOLOAD) - 0x1000 : { LONG(0) } > NOLOAD
    .b 0x30000 + SIZEOF (NOLOAD) : { LONG(1) } > NOLOAD
    .c 0x40000 + ALIGNOF (NOLOAD) : { LONG(2) } > NOLOAD
    .d LENGTH (NOLOAD) : { LONG(3) } > NOLOAD
}
