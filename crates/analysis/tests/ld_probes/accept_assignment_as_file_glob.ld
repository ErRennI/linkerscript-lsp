/* expect: assignment-as-file */
/* In a section body ld reads `x*=1` as a file name pattern, which matches
   no file: the link succeeds, and `x` is not assigned. */
SECTIONS {
  .text : { *(.text) x*=1; }
}
