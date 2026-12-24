/* ld reads `.text:` as the section name, and then wants `:`. */
SECTIONS {
  .text: { *(.text) }
}
