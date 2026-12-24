/* expect: assignment-as-file */
/* In a section body ld reads `_etext=.` as an input file name, which it
   cannot find. */
SECTIONS {
  .text : { *(.text) _etext=.; }
}
