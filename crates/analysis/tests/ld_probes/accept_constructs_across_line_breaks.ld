/* GNU ld reads these on across their line breaks, though the next line
   may look like the start of an output section: a tail, an address, an
   `AT(...)` or a list goes on there. */
MEMORY
{
    RAM : ORIGIN = 0x10000, LENGTH = 1M
    FLASH : ORIGIN = 0x200000, LENGTH = 1M
}
PHDRS { text PT_LOAD; }
base = 0x400000;
SECTIONS
{
    .x : { *(.x) } >
        RAM AT>
        FLASH :
        text =
        0x90909090
    .a :
    {
        *(.a
          .b)
        KEEP(*(
          .x))
    } > RAM
    .c 0x100
        : AT(
            ADDR(.x)
        ) { *(.c) } > RAM
    .d : AT(
        DEFINED(base) ? base
        : 0
    ) { *(.d) } > RAM
    .e
    base : { *(.e) }
    .f 0x1000 +
    SIZEOF(.x) : { *(.f) }
    OVERLAY 0x2000 +
    SIZEOF(.x) : { .o1 { *(.o1) } .o2 { *(.o2) } }
    .text : { *(.text) } > RAM
    .data : { *(.data) } > RAM
}
