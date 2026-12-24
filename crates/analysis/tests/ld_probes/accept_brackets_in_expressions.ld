/* GNU ld's EXPRESSION state has no `[` or `]`: it skips them with a
   warning, so that `x` is 1 + 2 * 3 here. The name of a section or region
   in SIZEOF, ORIGIN and the like it reads in its SCRIPT state, where `[`
   and `]` go on with the name. */
MEMORY { "R[1]" : ORIGIN = [0], LENGTH = 1M }
x = 1 + [ 2 ] * 3;
y = [x] ];
ASSERT([1], "m")
SECTIONS
{
  .text ALIGN(4) [ : AT([0x1000]) {
    . = ALIGN([4]);
    *(.text)
    FILL([0x90])
    LONG([1])
    z = DEFINED([x]) ? 1 : 0;
  } > "R[1]" =[0x90]
  .t[1] : { *(.data) } > "R[1]"
}
s = SIZEOF(.t[1]) + ORIGIN(R[1]) + LENGTH( R[1] );
