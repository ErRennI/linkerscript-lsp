/* In GNU ld's WILD state a pattern may start with any character of names
   there, such as `!`, `+`, `^`, `]`, `=`, `:` and `,`, written with more of
   them or alone (but `=`, `[` and `]` alone). The INPUT_SECTION_FLAGS
   glued to an empty comment below is a file name pattern, as `/` and `*`
   go on with the name there. */
SECTIONS
{
    .text : {
        *(!foo +foo ^foo ]foo =foo :foo ,foo ! + ^ : !=)
        KEEP(!*(.k)) KEEP(+*(.k)) KEEP(^*(.k)) KEEP(]*(.k))
        KEEP(=*(.k)) KEEP(:*(.k)) KEEP(,*(.k)) KEEP(!=*(.k))
        *(.text)
    }
    .o1 : { INPUT_SECTION_FLAGS/**/(!SHF_WRITE) *(.o1) }
}
