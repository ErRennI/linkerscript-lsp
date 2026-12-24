MEMORY
{
    RAM-2 (rwx) : ORIGIN = 0x1000, LENGTH = 0x10000
}
SECTIONS
{
    .text : { *(.text) } >RAM-2 AT>RAM-2
    .data : { *(.data) } >RAM-2
}
x = ORIGIN(RAM-2);
y = LENGTH(RAM-2);
