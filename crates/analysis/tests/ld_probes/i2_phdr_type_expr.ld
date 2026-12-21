PHDRS
{
    text 0x60000000 + 1;
    data (0x1 + 0) FLAGS(6);
}
SECTIONS
{
    .text : { *(.text) } :text
    .data : { *(.data) } :data
}
