/* GNU ld's grammar for input section descriptions: each of these links.
   A sort wraps one pattern, and nests as the grammar has it;
   EXCLUDE_FILE goes right before a pattern, inside any sort. */
SECTIONS
{
  .text : {
    KEEP(SORT(*)(SORT(.text)))
    *(SORT(SORT(.a)) SORT_BY_ALIGNMENT(SORT_BY_NAME(.b)))
    *(SORT(EXCLUDE_FILE(a.o) .c) REVERSE(SORT(.d)) SORT(SORT(REVERSE(.e))))
    *(SORT_NONE(REVERSE(.f)) SORT_BY_INIT_PRIORITY(REVERSE(.g)))
    *(EXCLUDE_FILE(a.o , b.o) .h .i)
    SORT(EXCLUDE_FILE(a.o) *)(.j)
    SORT_NONE(*)(.k)
    REVERSE(SORT(*))(.l , .m)
    SORT(CONSTRUCTORS)
    *(.text)
  }
}
