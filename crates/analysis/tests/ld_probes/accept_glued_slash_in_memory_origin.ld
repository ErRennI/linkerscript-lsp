/* expect: glued-operator */
/* ld reads the symbol `base/2`, warns "invalid origin for memory region
   R" and links with R at 0. */
base = 0x10000;
MEMORY
{
    R (rwx) : ORIGIN = base/2, LENGTH = 0x10000
}
SECTIONS
{
    .text : { *(.text) } >R
}
