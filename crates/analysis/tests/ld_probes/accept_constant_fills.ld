/* Fills GNU ld works out as it reads the script. */
MEMORY { R : o = 0x1000, l = 1M }
x = 0x90;
SECTIONS
{
  .text : { *(.text) FILL(0 ? x : 0x90) FILL(ORIGIN(R) + LENGTH(R)) } >R =1 ? 0x9090 : x
  .data : { *(.data) FILL(DEFINED(x) + CONSTANT(MAXPAGESIZE) + MAX(1, 2)) } >R =ALIGN(0, 4)
}
