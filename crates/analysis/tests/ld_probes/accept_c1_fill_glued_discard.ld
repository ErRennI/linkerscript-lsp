SECTIONS
{
    .text : { *(.text) } =0x90/DISCARD/ : { *(.comment) }
    .data : { *(.data) } = 0x90 /DISCARD/ : { *(.note) }
}
