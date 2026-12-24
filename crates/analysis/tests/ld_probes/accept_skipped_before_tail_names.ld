/* After `>`, `AT>` and `:` at the end of an output section GNU ld reads
   the name in its SCRIPT state, which skips `[`, `|`, `*` and the like
   before it with a warning. */
MEMORY { RAM : ORIGIN = 0, LENGTH = 1M  ROM : ORIGIN = 1M, LENGTH = 1M }
PHDRS { text PT_LOAD; }
SECTIONS
{
  .text : { *(.text) } > [RAM AT> |ROM :[text
  .data : { *(.data) } >*RAM AT>?ROM : %text
  .bss : { *(.bss) } > <RAM
}
