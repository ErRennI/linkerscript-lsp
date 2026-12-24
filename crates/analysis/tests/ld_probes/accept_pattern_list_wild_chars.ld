/* GNU ld reads pattern lists in its WILD state: a comma is part of the
   names around it, a slash and a star right after a name go on with it,
   and so do = and +=; it ignores > < | and % there, with a warning. */
SECTIONS
{
    .text : {
        *(.a, .b) *(.c,.d) *(.e , .f)
        *(.text/* g )
        *(.h=i .j+=k)
        *(.l >> .m | .n % .o < .p)
        KEEP(2/*.o(.q,))
        *(.text)
    }
}
