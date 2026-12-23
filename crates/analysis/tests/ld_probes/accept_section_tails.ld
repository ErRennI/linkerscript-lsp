/* GNU ld takes the parts of an output section's tail in this order, each
   once but the segments, with or without spaces; a section of an OVERLAY
   takes segments and a fill only. */
MEMORY { RAM : ORIGIN = 0, LENGTH = 1M  ROM : ORIGIN = 1M, LENGTH = 1M }
PHDRS { text PT_LOAD; data PT_LOAD; }
SECTIONS
{
  .text : { *(.text) } >RAM AT>ROM :text :data =0x90 ,
  .data : { *(.data) } > RAM AT > ROM : data = 0
  OVERLAY : { .o1 { *(.o1) } :data =0 .o2 { *(.o2) } } >RAM AT>ROM :data
}
