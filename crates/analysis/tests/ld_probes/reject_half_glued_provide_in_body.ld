/* In a section body `=1` is a name for ld, and PROVIDE wants `=`. */
SECTIONS {
  .text : { PROVIDE(x =1); *(.text) }
}
