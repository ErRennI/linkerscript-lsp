/* The keywords of GNU ld's SCRIPT state are syntax errors as the first
   word of an output section's address, as `ENTRY` here. */
SECTIONS { .text ENTRY : { *(.text) } }
