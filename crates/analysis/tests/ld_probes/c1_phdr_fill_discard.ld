PHDRS { text PT_LOAD; }
SECTIONS
{
    .text : { *(.text) } :text =0x90 /DISCARD/ : { *(.comment) }
    .data : { *(.data) } :text
}
