/* After a space, a quoted name or a `)`, a comment opens in PHDRS. */
PHDRS { p PT_LOAD /* c */ FLAGS(5)/**/; q (PT_NOTE)/**/; }
SECTIONS { .text : { *(.text) } :p }
