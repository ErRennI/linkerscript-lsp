/* In a section body GNU ld reads in its WILD state: a name goes on
   through `*`, `?` and `[`, so that a command name glued to one is a file
   pattern, and `|`, `%`, `<` and `>` are skipped with a warning, also
   between a keyword and its opening parenthesis. */
SECTIONS
{
  .text : {
    ENTRY*(.text)
    EXTERN* (.text)
    GROUP?(.text)
    HIDDEN[(.text)
    INPUT*?(.text)
    LD_FEATURE*(.text)
    NOCROSSREFS* (.text)
    OUTPUT?(.text)
    OUTPUT_ARCH[(.text)
    OUTPUT_FORMAT*?(.text)
    PROVIDE*(.text)
    REGION_ALIAS* (.text)
    SEARCH_DIR?(.text)
    STARTUP[(.text)
    TARGET*?(.text)
    KEEP|(*(.text))
    KEEP >(*(.text.x))
    LONG%(1)
    FILL<(0x90)
    PROVIDE|(p1 = 1);
    PROVIDE_HIDDEN %(p2 = 2);
    HIDDEN>(p3 = 3);
    INCLUDE|included/body_items.ld
    *(.text)
  }
  OVERLAY 0x2000 : {
    .o1 { OUTPUT*(.a) }
    .o2 { KEEP|(*(.b)) }
  }
}
