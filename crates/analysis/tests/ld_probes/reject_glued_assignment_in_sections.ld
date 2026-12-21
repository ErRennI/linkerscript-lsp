/* Directly in SECTIONS, ld reads names as in commands. */
SECTIONS {
  x=1;
  .text : { *(.text) }
}
