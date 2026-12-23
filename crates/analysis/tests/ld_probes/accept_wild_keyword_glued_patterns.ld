/* GNU ld 2.42 reads the longest name it can in a section body: a keyword
   with a character of patterns right after it is a file name pattern
   there, which matches no file here (map: no .r, as nothing goes in it). */
SECTIONS
{
    .text : { *(.text) }
    .r : { INCLUDE*e.ld KEEP*(.a) ASCIZ]* CONSTRUCTORS]* LINKER_VERSION?x }
}
