/* expect: segment-type */
/* `ABg` is no number for GNU ld 2.42 (`g` is no base letter), so it is
   the name of a type, which it does not know: "unknown phdr type". */
PHDRS { p ABg; }
SECTIONS { .text : { *(.text) } :p }
