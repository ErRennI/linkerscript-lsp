/* expect: syntax */
/* `AT(lma)` after the body of a section, where it does not go: ld reads
   `AT` as a keyword, which names no section. */
SECTIONS
{
    .a : { *(.a) } AT(0x100)
    .b : { *(.b) }
}
