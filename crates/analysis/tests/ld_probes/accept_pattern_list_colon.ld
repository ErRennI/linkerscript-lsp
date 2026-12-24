/* In GNU ld's WILD state `:` is a character of names, so in a list of
   section patterns `:` and `:foo` are patterns, even after a name that
   looks like the start of an output section: no `{` follows. */
SECTIONS {
  .text : { *(.text) *(.a : .b) }
  .data : { *(.data :foo) KEEP(*(.x : .y)) }
  .c : { *(EXCLUDE_FILE(: x.o) .c) }
}
