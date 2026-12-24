/* ld reads `OVERLAY:` as the name of an output section. */
SECTIONS {
  OVERLAY: { .o1 { *(.text) } }
}
