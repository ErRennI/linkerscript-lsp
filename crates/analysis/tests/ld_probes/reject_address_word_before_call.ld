/* GNU ld 2.42 reads the first word of an output section's address as it
   reads names in commands, `base+ALIGN` here, and then a `(`: a syntax
   error. */
base = 0x100;
SECTIONS { .text base+ALIGN(16) : { *(.text) } }
