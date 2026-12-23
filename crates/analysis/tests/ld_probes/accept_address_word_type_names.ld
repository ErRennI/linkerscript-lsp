/* Words that are keywords only in expressions are names as the first
   word of an output section's address, which GNU ld 2.42 reads in its
   SCRIPT state: here the symbols NOLOAD, COPY, TYPE and READONLY place
   the sections. SIZEOF_HEADERS is an expression there too. */
NOLOAD = 0x100000; COPY = 0x200000; TYPE = 0x300000; READONLY = 0x400000;
SECTIONS
{
  .text NOLOAD : { *(.text) }
  .data COPY (NOLOAD) : { *(.data) }
  .t2 TYPE + 0x100 : { *(.t2) }
  .t3 READONLY : AT(0x500000) { *(.t3) }
  .t4 SIZEOF_HEADERS : { *(.t4) }
}
