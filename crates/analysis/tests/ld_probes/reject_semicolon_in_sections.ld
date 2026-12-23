/* Directly in SECTIONS, GNU ld 2.42 takes a `;` only at the end of an
   assignment: after an output section and its tail it is a syntax
   error. */
MEMORY { RAM : ORIGIN = 0x100000, LENGTH = 1M }
SECTIONS { .text : { *(.text) } >RAM; .data : { *(.data) } >RAM }
