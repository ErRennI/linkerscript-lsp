/* A `~` alone is the complement operator for GNU ld, no name, and a
   syntax error after the name of `ENTRY`. */
ENTRY(_start ~)
SECTIONS { .text : { *(.text) } }
