/* expect: undefined-phdr */
/* `. = .;` makes .foo whatever the inputs, though it ends up empty, and
   GNU ld 2.42 stops with "section `.foo' assigned to non-existent phdr
   `nope'". A PHDRS in another script given with -T, before or after this
   one, that defines `nope` makes it link. */
PHDRS { text PT_LOAD; }
SECTIONS {
    .text : { *(.text) } :text
    .data : { *(.data) } :text
    .foo : { . = .; } :nope
}
