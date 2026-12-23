/* Numbers that GNU ld 2.42 reads as the first word of an output section's
   address: decimal digits, hexadecimal ones after 0x or a dollar sign,
   with K or M; in parentheses, an expression, where `1fx` is 0x1f. */
SECTIONS
{
  .text (1fx) : { *(.text) }
  .t1 0x10K : { *(.t1) }
  .t2 10K + 0x100 : { *(.t2) }
  .t3 $1fK : { *(.t3) }
  .t4 (7o) + 0x8000 : { *(.t4) }
}
