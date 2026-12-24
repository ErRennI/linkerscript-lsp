/* Written before a spaced operator, `=`, `:` and `,` are part of the
   target for ld: these assign `x=`, `x:y`, `x,y`, `x:`, `x+` and `a:b`. */
x= = 1;
x:y = 2;
x,y = 3;
x: = 4;
x+ = 5;
SECTIONS {
  a:b = 6;
  .text : { *(.text) }
}
