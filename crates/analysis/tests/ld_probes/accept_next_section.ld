/* `NEXT_SECTION` in `SIZEOF` and `ALIGNOF` is the next output section. */
SECTIONS
{
    .text : { *(.text) }
    x = SIZEOF(NEXT_SECTION) + ALIGNOF(NEXT_SECTION);
    .data : { *(.data) }
}
