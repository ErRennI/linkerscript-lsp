/* GNU ld reads a name alone as the type of a segment, also quoted or in
   parentheses: none of these names a symbol. */
PHDRS
{
  text "PT_LOAD" FLAGS(5);
  data (PT_LOAD);
  note (("PT_NOTE"));
}
SECTIONS
{
  .text : { *(.text) } :text
  .data : { *(.data) } :data
}
