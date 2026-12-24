/* GNU ld 2.42 reads the first word of an address as in commands, on
   through a `:`, also where it starts with `/`: with the `:` of the
   section after it, the address is the symbol "/a:" (map: .text at
   0x1000), "/a:b:" or "/:". */
"/a:" = 0x1000;
"/a:b:" = 0x2000;
"/:" = 0x3000;
SECTIONS {
    .text /a: : { *(.text) }
    .b /a:b: (NOLOAD) : { *(.b) }
    .c /: + 4 : { *(.c) }
    .data /a: ? 0x4000 : 0 : { *(.data) }
}
