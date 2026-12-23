/* In the first word of an output section's address, GNU ld 2.42 reads
   `o` and `org` as ORIGIN, and `l` and `len` as LENGTH, with a `(` after
   them: there a region named NOLOAD is no section type. */
MEMORY {
    RAM : ORIGIN = 0x10000, LENGTH = 0x100000,
    NOLOAD : ORIGIN = 0x200000, LENGTH = 0x10000
}
SECTIONS {
    .text o(RAM) : { *(.text) } > RAM
    .a org (RAM) + 0x1000 : { LONG(0) } > RAM
    .b l(RAM) - 0x1000 : { LONG(1) } > RAM
    .c len (RAM) - 0x800 : { LONG(2) } > RAM
    .d o (NOLOAD) : { LONG(3) } > NOLOAD
    .e org(NOLOAD) + 0x100 : { LONG(4) } > NOLOAD
}
