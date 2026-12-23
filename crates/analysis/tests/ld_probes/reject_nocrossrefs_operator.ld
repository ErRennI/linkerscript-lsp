/* `+` starts no name in the SCRIPT state of GNU ld: a syntax error. */
SECTIONS { .text : { *(.text) } .data : { *(.data) } }
NOCROSSREFS(.text + .data)
