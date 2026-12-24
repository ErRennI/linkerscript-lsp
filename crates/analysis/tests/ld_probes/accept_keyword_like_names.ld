/* None of these words is a keyword where GNU ld reads it: each is a
   name, and a quoted keyword is a name too. */
NOLOAD = 5;
FILEHDR = 1;
KEEP = 2;
"AT" = 3;
SECTIONS
{
  .text : { *(.text) l = 1; NEXT = 2; }
  KEEP (NOLOAD) : { *(.keep) }
  FILL : { *(.fill) }
  x = "AT" + SIZEOF_HEADERS + "NOLOAD";
}
ASSERT(1, AT/2);
