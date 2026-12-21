/* In a section body ld reads `x=1` as one name of its WILD state. */
SECTIONS {
  .text : { PROVIDE(x=1); *(.text) }
}
