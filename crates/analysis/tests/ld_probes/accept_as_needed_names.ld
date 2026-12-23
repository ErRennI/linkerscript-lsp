/* AS_NEEDED nested in itself, as GNU ld 2.42 reads it, and a quoted file
   name: ld finds them and links. */
INPUT(AS_NEEDED(AS_NEEDED(inputs/empty.txt)) "inputs/empty.txt")
SECTIONS { .text : { *(.text) } }
