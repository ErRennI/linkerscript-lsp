/* expect: syntax */
/* A pattern list left unclosed before a section with an address. */
SECTIONS
{
    .a : { *(.a
    .b 0x100 : { *(.b) }
}
