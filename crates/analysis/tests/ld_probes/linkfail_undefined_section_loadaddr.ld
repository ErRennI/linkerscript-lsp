/* expect: undefined-section */
/* ld fails with "undefined section `.nosuch' referenced in expression". */
SECTIONS
{
    .text : { *(.text) }
    x = LOADADDR(.nosuch);
}
