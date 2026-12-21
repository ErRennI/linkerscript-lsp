/* A fill expression ends before `/DISCARD/`, which GNU ld reads as one
   token even in an expression. */
SECTIONS
{
    .text : { *(.text) } =0x90 /DISCARD/ : { *(.comment) }
}
