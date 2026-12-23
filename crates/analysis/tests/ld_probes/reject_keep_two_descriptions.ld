/* `KEEP` takes one input section description: a syntax error at the
   second. */
SECTIONS { .text : { KEEP(*(.text) *(.data)) } }
