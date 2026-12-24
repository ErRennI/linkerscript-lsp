/* GNU ld reads these on across their line breaks, though the next line
   may look like the start of an output section: a tail, an address, an
   `AT(...)` or a list goes on there. A tail whose region, segment or fill
   starts a line takes it, also where the next section follows it on that
   line. */
MEMORY
{
    RAM : ORIGIN = 0x10000, LENGTH = 1M
    FLASH : ORIGIN = 0x200000, LENGTH = 1M
}
PHDRS { text PT_LOAD; data PT_LOAD; }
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
    .g : { *(.g) } >
        RAM .h : { *(.h) } > RAM AT>
        FLASH .i : { *(.i) } >
        "RAM" .j : { *(.j) } >
        /* c */ RAM .k : { *(.k) } :
        text .l : { *(.l) } :text :
        data .m : { *(.m) } :
        data /DISCARD/ : { *(.discard) } :
        text OVERLAY 0x3000 : { .o3 { *(.o3) } } =
        CONSTANT(MAXPAGESIZE) .n : { *(.n) } =
        ORIGIN(FLASH) .p : { *(.p) } =
        MAX(1, 2) .q : { *(.q) } =
        ABSOLUTE(0x90) .r : { *(.r) } =
        LENGTH(RAM) + 1 .s : { *(.s) } =
        CONSTANT(MAXPAGESIZE) .t 0x100 : AT(0x6000) { *(.t) } =
        LENGTH(RAM) /DISCARD/ : { *(.discard2) }
    OVERLAY 0x4000 : { .o4 { *(.o4) } } >
        RAM .u : { *(.u) }
    OVERLAY 0x5000 : { .o5 { *(.o5) } } =
        LENGTH(RAM) .v : { *(.v) }
    .text : { *(.text) } > RAM
    .data : { *(.data) } > RAM
}
