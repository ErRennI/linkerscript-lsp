/* expect: undefined-phdr */
/* No input section goes in .foo, whose body makes nothing, and GNU ld
   2.42 links this: it stops at a segment that PHDRS does not define only
   for a section that it makes. It makes no /DISCARD/, and no ONLY_IF_RW
   section that has no writable input section. */
PHDRS { text PT_LOAD; }
SECTIONS {
    .text : { *(.text) } :text
    .foo : { *(.nope) } :nope
    /DISCARD/ : { *(.comment) } :nope
    .g : ONLY_IF_RW { LONG(0) } :nope
}
