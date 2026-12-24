/* expect: undefined-region */
/* After `>`, `AT>` and `:` at the end of an output section, GNU ld reads a
   name on through `:`, `,` and `=`: `RAM:text` is one region, which ld
   warns is not declared, and places the section in its default region.
   Quoted, such a name can be declared in MEMORY. */
MEMORY
{
  RAM : ORIGIN = 0x400000, LENGTH = 0x100000
  "RAM:data" : ORIGIN = 0x600000, LENGTH = 0x100000
}
PHDRS { text PT_LOAD; data PT_LOAD; }
SECTIONS
{
  .text : { *(.text) } >RAM:text :text
  .data : { *(.data) } >RAM:data AT>RAM:text :data
  .bss : { *(.bss) } >RAM, :data
}
