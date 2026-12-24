SECTIONS
{
    .text : {
        *(.text)
        _etext=.
    .data : { *(.data) }
}
