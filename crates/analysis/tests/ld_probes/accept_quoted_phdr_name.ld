/* A segment may be named by a quoted string in PHDRS; `:p` and `:"p"`
   both place a section in it. */
PHDRS
{
    "p" PT_LOAD ;
    "q r" PT_LOAD ;
}
SECTIONS
{
    .text : { *(.text) } :p
    .data : { *(.data) } :"p"
    .bss : { *(.bss) } :"q r"
}
