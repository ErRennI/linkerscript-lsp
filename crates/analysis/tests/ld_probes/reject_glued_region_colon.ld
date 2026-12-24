/* ld reads `R1:` as the region name, and then wants `:`. */
MEMORY {
  R1: ORIGIN = 0x400000, LENGTH = 16M
}
