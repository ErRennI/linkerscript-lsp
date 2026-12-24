/* GNU ld 2.42 links these: a space before the operator, an operator that
   is no character of file names, or a quoted target ends the name. */
x =1;
y = 2;
y +=1;
y*=2;
y<<=1;
y&=7;
y^=1;
"q"=1;
PROVIDE(p =1);
SECTIONS {
  . =0x400000;
  s =1;
  .text : { *(.text) }
}
