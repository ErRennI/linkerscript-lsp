/* The GNU ld manual writes INPUT_SECTION_FLAGS with a space before its
   parenthesis; ld links these and places the sections by their flags. */
SECTIONS
{
  .text : { INPUT_SECTION_FLAGS (SHF_MERGE & SHF_STRINGS) *(.text) }
  .text2 : { INPUT_SECTION_FLAGS (!SHF_WRITE) *(.text) }
  .text3 : { INPUT_SECTION_FLAGS
    (SHF_ALLOC) *(.text) }
  .text4 : { INPUT_SECTION_FLAGS /* flags */ (SHF_ALLOC) *(.text) }
}
