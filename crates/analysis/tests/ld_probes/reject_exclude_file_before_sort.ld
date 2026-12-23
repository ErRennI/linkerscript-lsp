/* `EXCLUDE_FILE` goes inside `SORT` for GNU ld, not before it: a syntax
   error. */
SECTIONS { .text : { EXCLUDE_FILE(a.o) SORT(*)(.text) } }
