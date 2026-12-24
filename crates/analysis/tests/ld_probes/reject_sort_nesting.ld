/* GNU ld does not take `SORT` in `SORT_NONE`: a syntax error. */
SECTIONS { .text : { *(SORT_NONE(SORT(.text))) } }
