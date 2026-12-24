/* expect: unknown-section-flag */
/* GNU ld reads the flags of INPUT_SECTION_FLAGS as names of patterns:
   SHF_ALLOC with a comment glued to it is one flag, which ld does not
   know. It warns "unrecognized INPUT_SECTION_FLAG", and the description
   matches no section. */
SECTIONS
{
  .x : { INPUT_SECTION_FLAGS(SHF_ALLOC/*c*/ & SHF_EXECINSTR) *(.text) }
  .text : { *(.text) }
  .data : { KEEP(INPUT_SECTION_FLAGS(!SHF_EXECINSTR) *(.data)) }
}
