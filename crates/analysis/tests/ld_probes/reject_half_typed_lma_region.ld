/* expect: syntax */
/* A region name left out after `AT>` at the end of a line. */
SECTIONS
{
    .a : { *(.a) } AT>
    .b : { *(.b) }
}
