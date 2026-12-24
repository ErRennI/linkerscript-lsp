/* In a section body ld reads the target in its WILD state, so these
   assign `a:b`, `a*b`, `a,b`, `a=b`, `x`, `q`, `c:d` and `e`, and `x/`
   followed by an empty comment. */
SECTIONS {
  .text : {
    a:b = 1;
    a*b = 2;
    a,b = 3;
    a=b = 4;
    x/**/ = 5;
    x =(6);
    "q" = 7;
    HIDDEN(c:d = 8);
    PROVIDE( e = 9 );
    *(.text)
  }
}
