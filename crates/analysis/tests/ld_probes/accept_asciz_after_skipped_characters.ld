/* GNU ld 2.42 reads the text of ASCIZ in its WILD state, which skips
   these characters with a warning, "ignoring invalid character", and
   places the text after them (map: .r is 6 bytes). */
SECTIONS
{
    .text : { *(.text) }
    .r : { ASCIZ|"x" ASCIZ %"y" ASCIZ|
        z }
}
