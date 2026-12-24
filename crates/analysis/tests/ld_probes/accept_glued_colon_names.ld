/* ld links these: a space, a number or a `)` ends a name, and a name
   that ends in `:` is followed by the `:` of its section or region. */
MEMORY {
  R1:x (rwx) : ORIGIN = 0x400000, LENGTH = 16M
  R2: : ORIGIN = 0x2000000, LENGTH = 1M
  R3 :ORIGIN =0x3000000, LENGTH =1M
}
SECTIONS {
  .t: : { *(.text) }
  .u:v : { *(.data) }
  .a :{ *(.a) }
  .b (NOLOAD): { *(.b) }
  .c 0x500000: { *(.c) }
  OVERLAY : { .o1: { *(.o1) } .o2:{ *(.o2) } }
}
