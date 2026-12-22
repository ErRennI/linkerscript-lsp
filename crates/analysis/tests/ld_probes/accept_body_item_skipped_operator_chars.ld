/* In a section body GNU ld skips `|`, `%`, `<` and `>`, warning "ignoring
   invalid character", and reads the item after them as if they were not
   there; alone, they are skipped too. */
SECTIONS
{
    .a : {
        |
        %
        < > || << |;
        %%%% *(.text)
        |KEEP(*(.text))
        >PROVIDE(y = 1);
        |x = 1;
        <*(.data)
        |LONG(1)
        *(.rodata) |
    }
}
