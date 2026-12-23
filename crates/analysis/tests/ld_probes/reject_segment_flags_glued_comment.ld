/* `FLAGS/` is one name for GNU ld in PHDRS: "PHDRS syntax error". */
PHDRS { p PT_LOAD FLAGS/**/(5); }
SECTIONS { .text : { *(.text) } :p }
