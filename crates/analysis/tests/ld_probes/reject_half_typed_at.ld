/* expect: syntax */
/* `AT(` at the end of a line, after a body and before one. */
SECTIONS
{
    .a : { *(.a) } AT(
    .b : { *(.b) }
    .c : AT(
    .d : { *(.d) }
}
