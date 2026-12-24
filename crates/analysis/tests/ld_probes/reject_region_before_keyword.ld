/* expect: syntax */
/* A region at the start of a line, and after it what would be the next
   section, named by a keyword: no section starts at `ALIGN`. */
MEMORY
{
    RAM : ORIGIN = 0, LENGTH = 1M
    FLASH : ORIGIN = 0x200000, LENGTH = 1M
}
SECTIONS
{
    .a : { *(.a) } > RAM AT>
    FLASH ALIGN(4) : { *(.b) }
    .text : { *(.text) }
}
