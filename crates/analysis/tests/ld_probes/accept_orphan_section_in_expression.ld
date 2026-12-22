/* `.data` of the object is placed as an orphan, so it is an output section. */
SECTIONS
{
    .text : { *(.text) }
    x = SIZEOF(.data);
}
