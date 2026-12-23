/* expect: invalid-character */
/* Characters that start an operator in expressions, but no token where
   GNU ld reads commands (its SCRIPT state): ld skips them with a warning,
   as it does `@`. */
| x = 1;
y | = 2;
z <= 3;
w ?= 4;
y ||= 5;
u [ = 6;
PROVIDE(t % = 7);
PROVIDE & (s = 8);
ENTRY ^ (_start *)
OUTPUT_FORMAT(elf64-x86-64 ])
NOCROSSREFS(? .text << .data)
MEMORY
{
  % RAM ? : ORIGIN = 0x400000, LENGTH = 0x100000
  ROM (| rx) : ORIGIN = 0x600000, LENGTH = 0x100000
}
REGION_ALIAS(* "A", RAM)
PHDRS { | text PT_LOAD; % data PT_LOAD; }
SECTIONS * {
  | r <= 1;
  .text & 0x400000 : { *(.text) } ? >RAM | AT>RAM :text
  ** .data : { *(.data) } >RAM :data
  OVERLAY 0x500000 : AT(0x8000) { [ .o1 | { *(.o1) } ] .o2 < { *(.o2) } }
  ENTRY ? (_start)
  &&
}
INSERT | AFTER .text
