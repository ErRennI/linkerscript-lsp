/* Name arguments of functions as GNU ld reads them: names in expressions
   for `DEFINED` and `CONSTANT`, names in commands for the others. */
SECTIONS { .text : { *(.text) } .data : { *(.data) } }
x = DEFINED("a") + DEFINED(a/b) + DEFINED( a ) + DEFINED(.) + DEFINED(a~b);
y = CONSTANT(MAXPAGESIZE) + CONSTANT( "COMMONPAGESIZE" );
z = SEGMENT_START(text-segment , 0) + SEGMENT_START(NOLOAD ,0) + SEGMENT_START(.a=1 , 0) + SEGMENT_START(a:b , 0)
    + SEGMENT_START(. , 0);
w = SIZEOF(.text ) + ADDR( .data);
