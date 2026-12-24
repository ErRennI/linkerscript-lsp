/* expect: undefined-phdr */
/* No section goes in .foo, and GNU ld 2.42 links this: it stops at a
   segment that PHDRS does not define only for a section that is not
   empty. */
PHDRS { text PT_LOAD; }
SECTIONS {
    .text : { *(.text) } :text
    .foo : { *(.nope) } :nope
}
