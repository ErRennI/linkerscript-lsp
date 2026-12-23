/* `:NONE` assigns the section to no segment, which GNU ld 2.42 counts as
   an assignment: it links, with "allocated section `.text' not in
   segment" warnings, and no "no sections assigned to phdrs". */
PHDRS { p PT_LOAD; }
SECTIONS { .text : { *(.text) } :NONE }
