/* GNU ld reads `$` and hexadecimal digits as a number in commands and
   expressions, and hexadecimal digits with a base suffix as one in
   expressions: `ABh` is 0xab, `bad` 0 there; elsewhere they are names. */
SECTIONS
{
  .text $1000 : { *(.text) $AB = 1; }
}
ABh = 2;
x = ABh + ABX + $1f + $1fK + Dh;
y = bad;
ENTRY(ABh)
