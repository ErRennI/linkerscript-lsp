/* expect: undefined-section */
/* ld fails with "undefined section `.nosuch' referenced in expression": no input
 * section of that name is there to be an orphan output section. */
SECTIONS
{
    .text : { *(.text) }
    x = LOADADDR(.nosuch);
}
