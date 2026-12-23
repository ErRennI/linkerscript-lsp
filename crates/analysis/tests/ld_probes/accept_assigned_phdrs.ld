/* One output section assigned to a segment of PHDRS; the next one goes
   in the same segment. */
PHDRS { text PT_LOAD; }
SECTIONS { .text : { *(.text) } :text .data : { *(.data) } }
