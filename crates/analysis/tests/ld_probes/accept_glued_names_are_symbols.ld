/* In expressions GNU ld reads `y/2` and `a~b` as symbol names, here
   defined; the assertions fail if it read a division or an operator. */
y = 0x1000;
y/2 = 0x4000;
a~b = 16;
MEMORY
{
    R (rwx) : ORIGIN = y/2 * 2, LENGTH = a~b * 0x1000
}
SECTIONS
{
    .text y/2 : AT(y/2) ALIGN(a~b) SUBALIGN(a~b) { *(.text) . = ALIGN(a~b); BYTE(a~b) }
    .data : { *(.data) } >R
    ASSERT(ADDR(.text) == y/2, "address")
}
ASSERT(y/2 == 0x4000, "y/2");
ASSERT(LOADADDR(.text) == 0x4000 && ALIGNOF(.text) == 16, "load address and alignment");
ASSERT(ORIGIN(R) == 0x8000 && LENGTH(R) == 0x10000, "region");
PROVIDE(z = a~b);
ASSERT(DEFINED(y/2) && z == 16, "z");
