/* expect: syntax */
/* A region name left out after `>` at the end of a line. */
SECTIONS
{
    .a : { *(.a) } >
    .b : { *(.b) }
}
