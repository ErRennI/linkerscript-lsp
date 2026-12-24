/* expect: undefined-phdr */
/* GNU ld 2.42 parses this, and stops with "section `.text' assigned to
   non-existent phdr `nope'", as an input section goes in .text. */
PHDRS { text PT_LOAD; }
SECTIONS {
    .foo : { *(.nope) } :text
    .text : { *(.text) } :nope
}
