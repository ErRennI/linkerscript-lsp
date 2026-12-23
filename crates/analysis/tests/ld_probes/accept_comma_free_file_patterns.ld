/* Input section descriptions with no comma between them, and commas
   alone among section patterns, which match no section. */
SECTIONS { .text : { *(.text) *(.data , .rodata) KEEP(*(.init)) } }
