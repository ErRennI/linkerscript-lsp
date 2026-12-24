/* GNU ld reads the message of ASSERT as one name, or a quoted string:
   it names no symbol, and `/` and `~` are part of it. */
a = 1;
ASSERT(1, stack_overflow);
ASSERT(a, a/2);
x = ASSERT(1, a~b);
SECTIONS
{
  .text : { *(.text) . = ASSERT(1, $x.y/2x); }
}
