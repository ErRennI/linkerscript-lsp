/* expect: syntax */
/* A fill pattern left out after `=` at the end of a line. */
SECTIONS
{
    .a : { *(.a) } =
    .b : { *(.b) }
}
