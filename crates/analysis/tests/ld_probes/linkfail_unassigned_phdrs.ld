/* expect: unassigned-phdrs */
/* GNU ld 2.42 stops with "no sections assigned to phdrs" where PHDRS
   declares segments and no output section is assigned to one. */
PHDRS { text PT_LOAD; }
SECTIONS { .text : { *(.text) } }
