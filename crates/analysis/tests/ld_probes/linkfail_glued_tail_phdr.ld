/* expect: undefined-phdr */
/* GNU ld reads `text=0x90` as one segment, which PHDRS does not define:
   "section `.text' assigned to non-existent phdr `text=0x90'". */
PHDRS { text PT_LOAD; }
SECTIONS
{
  .text : { *(.text) } :text=0x90
  .data : { *(.data) } :text
}
