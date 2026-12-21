/* A `/*` after a number after a `/` opens a comment in an expression
   when an operator comes before it: ld ends a name at `*`, `-` or `+`. */
a = 8;
x1 = a-1/2/*c*/;
x2 = a*8/2/*c*/;
x3 = 1+a+4/2/*c*/;
x4 = 2*3/4/*c*/;
x5 = 2 *3/4/*c*/;
MEMORY
{
    RAM (rwx) : ORIGIN = 0x20000000, LENGTH = 64*1024/2/*half*/
}
SECTIONS
{
    .text : { . = . + 4*1024/2/*half*/; *(.text) } >RAM
}
