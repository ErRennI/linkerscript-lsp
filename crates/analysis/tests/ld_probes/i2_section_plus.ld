SECTIONS
{
    .x+y : { *(.text) }
    .d+e : { *(.data) }
}
a = SIZEOF(.x+y);
b = ADDR(.d+e) + LOADADDR(.d+e) + ALIGNOF(.x+y);
