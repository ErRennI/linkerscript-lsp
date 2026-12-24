/* GNU ld 2.42 reads the first word of an output section's address in its
   SCRIPT state, where `1fx` is the number 1 and then the name `fx`: a
   syntax error (in expressions `1fx` is 0x1f). */
SECTIONS { .text 1fx : { *(.text) } }
